use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::{
    AnimationExt as _, AnyElement, Context, Div, ElementId, InteractiveElement as _,
    IntoElement, MouseButton, MouseDownEvent, ParentElement as _, SharedString, Styled, canvas,
    component::{StyledExt as _, scroll::ScrollableElement as _},
    div, prelude::FluentBuilder as _, px, relative, svg,
};

use crate::PlaygroundApp;
use crate::accent_label_ink;
use crate::activity::{
    ChecklistStep, EVENT_MILESTONES_MS, IntervalStatus, PlaybackState, SCENARIO_PROMPT,
    SimulatedToolCall, TOTAL_DURATION_MS, TimelineTrackBounds, format_seconds,
};
use crate::model::ChecklistStatus;
use crate::ui::assets::provider_svg_path;
use crate::ui::palette::OledPalette;
use crate::ui::primitives::{
    BadgeTone, ButtonVariant, action_button, chrome_pill, empty_state_hint, status_badge,
    surface_card,
};

pub(crate) const CHECKLIST_DOT_PULSE_MS: u64 = 1_200;
const CHECKLIST_DOT_MIN_OPACITY: f32 = 0.4;
const CHECKLIST_DOT_MAX_OPACITY: f32 = 1.0;
const CHECKLIST_DOT_STATIC_OPACITY: f32 = 0.85;
/// Clockwise quarter-phase offsets around the 2×2 indicator dots:
/// `[top-left, top-right, bottom-right, bottom-left]`.
const CHECKLIST_DOT_PHASES_CLOCKWISE: [f32; 4] = [0.0, 0.25, 0.5, 0.75];

pub(crate) fn checklist_dot_pulse_opacity(delta: f32, phase: f32) -> f32 {
    let wave = 0.5 + 0.5 * ((delta - phase) * std::f32::consts::TAU).cos();
    CHECKLIST_DOT_MIN_OPACITY + (CHECKLIST_DOT_MAX_OPACITY - CHECKLIST_DOT_MIN_OPACITY) * wave
}

impl PlaygroundApp {
    pub(crate) fn seek_activity_from_track_x(
        &mut self,
        x_px: f32,
        track: TimelineTrackBounds,
        cx: &mut Context<Self>,
    ) {
        let discrete_only = self.state.motion_spec().is_reduced();
        if self.state.activity.seek_from_track_x(x_px, track, discrete_only) {
            self.record_activity_seek_feedback(discrete_only);
            cx.notify();
        }
    }

    fn record_activity_seek_feedback(&mut self, discrete_only: bool) {
        let time_label = format_seconds(self.state.activity.elapsed_ms);
        self.state.last_feedback = if self.state.activity.playback == PlaybackState::Completed {
            format!("Seeked timeline to {time_label} (complete).")
        } else if discrete_only {
            format!(
                "Seeked timeline to event {}/{} ({time_label}).",
                self.state.activity.current_milestone_index() + 1,
                EVENT_MILESTONES_MS.len()
            )
        } else {
            format!("Seeked timeline to {time_label} (paused).")
        };
    }

    pub(crate) fn render_activity_stage(
        &self,
        p: &OledPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let activity = &self.state.activity;
        let motion_spec = self.state.motion_spec();
        let discrete_mode = motion_spec.is_reduced();
        let selected_ink = accent_label_ink(p);
        let rad = px(6.);

        let is_playing = activity.playback == PlaybackState::Playing;
        let is_completed = activity.playback == PlaybackState::Completed;
        let can_prev = activity.can_step_prev();
        let can_next = activity.can_step_next();

        let steps = activity.checklist_steps();
        let all_tools = activity.all_tool_calls();
        let visible_tools = activity.visible_tool_calls();
        let progress = activity.progress_fraction();
        let allow_pulse = motion_spec.allow_ambient_pulse() && is_playing;

        let primary_control = if is_completed {
            action_button(
                "activity-replay-primary",
                p,
                ButtonVariant::Primary,
                "Replay",
                px(11.5),
                rad,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.prevent_default();
                    this.restart_activity_playback(cx);
                }),
            )
        } else if is_playing {
            action_button(
                "activity-pause-btn",
                p,
                ButtonVariant::Secondary,
                "Pause",
                px(11.5),
                rad,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.prevent_default();
                    this.toggle_activity_playback(cx);
                }),
            )
        } else {
            action_button(
                "activity-resume-btn",
                p,
                ButtonVariant::Primary,
                "Resume",
                px(11.5),
                rad,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.prevent_default();
                    this.toggle_activity_playback(cx);
                }),
            )
        };

        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scrollbar()
            .child(
                div()
                    .w_full()
                    .max_w(px(720.))
                    .mx_auto()
                    .px_4()
                    .py_2()
                    .flex()
                    .flex_col()
                    .gap_2()
                    // Compact header with title, local simulation label, playback clock, and controls
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .text_size(px(14.))
                                                    .font_semibold()
                                                    .text_color(p.ink_1)
                                                    .child("Agent activity"),
                                            )
                                            .child(status_badge(
                                                p,
                                                "Local simulation",
                                                BadgeTone::Neutral,
                                            )),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .flex_wrap()
                                            .gap_1p5()
                                            .child(
                                                div()
                                                    .px(px(6.))
                                                    .py(px(2.))
                                                    .rounded(px(4.))
                                                    .bg(p.bg_1)
                                                    .border_1()
                                                    .border_color(p.line)
                                                    .text_size(px(11.))
                                                    .font_medium()
                                                    .text_color(p.ink_2)
                                                    .child(format!(
                                                        "{} / {}",
                                                        format_seconds(activity.elapsed_ms),
                                                        format_seconds(TOTAL_DURATION_MS)
                                                    )),
                                            )
                                            .child(
                                                chrome_pill("activity-prev-btn", p, false, rad)
                                                    .border_1()
                                                    .border_color(p.line)
                                                    .when(!can_prev, |d| d.opacity(0.45))
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(|this, _, window, cx| {
                                                            window.prevent_default();
                                                            this.step_activity_prev(cx);
                                                        }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(11.5))
                                                            .text_color(p.ink_2)
                                                            .child("Prev"),
                                                    ),
                                            )
                                            .child(primary_control)
                                            .child(
                                                chrome_pill("activity-next-btn", p, false, rad)
                                                    .border_1()
                                                    .border_color(p.line)
                                                    .when(!can_next, |d| d.opacity(0.45))
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(|this, _, window, cx| {
                                                            window.prevent_default();
                                                            this.step_activity_next(cx);
                                                        }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(11.5))
                                                            .text_color(p.ink_2)
                                                            .child("Next"),
                                                    ),
                                            )
                                            .when(!is_completed, |d| {
                                                d.child(
                                                    chrome_pill(
                                                        "activity-restart-btn",
                                                        p,
                                                        false,
                                                        rad,
                                                    )
                                                    .border_1()
                                                    .border_color(p.line)
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(|this, _, window, cx| {
                                                            window.prevent_default();
                                                            this.restart_activity_playback(cx);
                                                        }),
                                                    )
                                                    .child(
                                                        svg()
                                                            .path("icons/revert.svg")
                                                            .size(px(11.5))
                                                            .text_color(p.ink_3),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(11.5))
                                                            .text_color(p.ink_2)
                                                            .child("Replay"),
                                                    ),
                                                )
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(p.ink_3)
                                    .child(SCENARIO_PROMPT),
                            ),
                    )
                    // Central synchronized checklist & horizontal timeline
                    .child(self.render_timeline_surface(
                        p,
                        &steps,
                        activity.elapsed_ms,
                        progress,
                        is_completed,
                        discrete_mode,
                        allow_pulse,
                        selected_ink,
                        cx,
                    ))
                    // Progressive simulated tool calls
                    .child(self.render_tool_calls_section(
                        p,
                        &visible_tools,
                        all_tools.len(),
                        activity.elapsed_ms,
                        selected_ink,
                        cx,
                    ))
                    // Streaming final reply & resting state
                    .child(self.render_reply_section(p, selected_ink, cx))
                    // Quiet keyboard & pointer shortcut hints
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap_2p5()
                            .child(empty_state_hint(
                                "hint-activity-click",
                                p,
                                "Click",
                                if discrete_mode {
                                    "Snap timeline"
                                } else {
                                    "Seek timeline"
                                },
                            ))
                            .child(empty_state_hint("hint-activity-pause", p, "Space", "Pause / resume"))
                            .child(empty_state_hint("hint-activity-step", p, "Left / Right", "Step events"))
                            .child(empty_state_hint("hint-activity-close", p, "Esc", "Close overlay")),
                    ),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_timeline_surface(
        &self,
        p: &OledPalette,
        steps: &[ChecklistStep],
        elapsed_ms: u32,
        progress: f32,
        is_completed: bool,
        discrete_mode: bool,
        allow_pulse: bool,
        selected_ink: gpui_kit::Rgba,
        cx: &mut Context<Self>,
    ) -> Div {
        let activity = &self.state.activity;
        let collapsed = activity.checklist_collapsed;
        let hover_bg = p.hover;
        let phase_label = activity.current_phase_label();
        let (done_n, total_n) = activity.checklist_progress();
        let collapsed_summary = activity.checklist_collapsed_summary();
        let milestone_num = activity.current_milestone_index() + 1;
        let milestone_total = EVENT_MILESTONES_MS.len();

        let header_summary = if collapsed {
            format!("· {collapsed_summary}")
        } else {
            format!("· {phase_label}")
        };

        let mut card = surface_card(p, false, px(9.))
            // Compact clickable checklist + timeline header
            .child(
                div()
                    .id("activity-checklist-header")
                    .px_3()
                    .py_1p5()
                    .when(!collapsed, |d| d.border_b_1().border_color(p.line))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover_bg))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            window.prevent_default();
                            this.toggle_activity_checklist(cx);
                        }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                svg()
                                    .path(if collapsed {
                                        "icons/chevron-right.svg"
                                    } else {
                                        "icons/chevron-down.svg"
                                    })
                                    .size(px(11.5))
                                    .flex_shrink_0()
                                    .text_color(p.ink_3),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(12.))
                                    .font_semibold()
                                    .text_color(p.ink_1)
                                    .child(format!("Steps · {done_n}/{total_n}")),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(11.5))
                                    .text_color(p.ink_2)
                                    .child(header_summary),
                            )
                            .when(discrete_mode && !collapsed, |d| {
                                d.child(status_badge(p, "Discrete", BadgeTone::Neutral))
                            }),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.))
                            .text_color(p.ink_3)
                            .child(format!("Event {milestone_num}/{milestone_total}")),
                    ),
            );

        if collapsed {
            return card;
        }

        for (idx, step) in steps.iter().enumerate() {
            let status = step.status_at(elapsed_ms);
            let status_label = step.active_label_at(elapsed_ms);
            let active_ms = step.active_elapsed_ms(elapsed_ms);
            let lane_bounds = Rc::new(Cell::new(None::<TimelineTrackBounds>));
            let lane_bounds_click = lane_bounds.clone();

            let mut lane = div()
                .id(ElementId::Name(SharedString::from(format!(
                    "activity-timeline-lane-{idx}"
                ))))
                .relative()
                .flex_1()
                .min_w(px(100.))
                .h(px(22.))
                .rounded(px(4.))
                .flex()
                .items_center()
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        if let Some(track) = lane_bounds_click.get() {
                            this.seek_activity_from_track_x(ev.position.x.into(), track, cx);
                        }
                    }),
                )
                // Full-width base rail
                .child(div().w_full().h(px(8.)).rounded(px(3.)).bg(p.bg_2))
                // Quarter-axis guide hairlines
                .child(axis_guide(p, 0.25))
                .child(axis_guide(p, 0.50))
                .child(axis_guide(p, 0.75));

            // Render each scheduled interval & active/completed fill on the shared axis
            for seg in &step.segments {
                let start_frac = seg.start_ms as f32 / TOTAL_DURATION_MS as f32;
                let total_seg_frac =
                    (seg.end_ms.saturating_sub(seg.start_ms)) as f32 / TOTAL_DURATION_MS as f32;
                let seg_status = seg.status_at(elapsed_ms);
                let filled_ms = seg.filled_end_ms(elapsed_ms).saturating_sub(seg.start_ms);
                let filled_frac = filled_ms as f32 / TOTAL_DURATION_MS as f32;

                // Quiet scheduled slot outline so parallel overlap is readable from frame 1
                lane = lane.child(
                    div()
                        .absolute()
                        .top(px(7.))
                        .left(relative(start_frac))
                        .w(relative(total_seg_frac))
                        .h(px(8.))
                        .rounded(px(3.))
                        .bg(p.bg_1)
                        .border_1()
                        .border_color(p.line),
                );

                // Filled progress bar for active or completed portion
                if filled_frac > 0.0 {
                    let is_seg_active = seg_status == IntervalStatus::Active;
                    let fill_bg = if is_seg_active {
                        p.signal
                    } else if p.is_light {
                        p.line_strong
                    } else {
                        p.bg_3
                    };
                    let fill_border = if is_seg_active {
                        p.signal
                    } else {
                        p.line_strong
                    };

                    lane = lane.child(
                        div()
                            .absolute()
                            .top(px(7.))
                            .left(relative(start_frac))
                            .w(relative(filled_frac))
                            .h(px(8.))
                            .rounded(px(3.))
                            .bg(fill_bg)
                            .border_1()
                            .border_color(fill_border),
                    );
                }
            }

            // Synchronized vertical playhead hairline across all rows
            let playhead = div()
                .absolute()
                .top(px(1.))
                .bottom(px(1.))
                .w(px(1.5))
                .bg(if is_completed { p.ink_3 } else { p.signal });
            let playhead = if progress >= 0.999 {
                playhead.right(px(0.))
            } else {
                playhead.left(relative(progress))
            };
            lane = lane.child(playhead).child(
                canvas(
                    move |bounds, _window, _cx| {
                        lane_bounds.set(Some(TimelineTrackBounds {
                            left_px: bounds.origin.x.into(),
                            width_px: bounds.size.width.into(),
                        }));
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0()
                .size_full(),
            );

            let right_status = div()
                .w(px(68.))
                .flex_shrink_0()
                .flex()
                .flex_col()
                .items_end()
                .gap(px(1.))
                .child(
                    div()
                        .text_size(px(11.))
                        .when(status == ChecklistStatus::InProgress, |d| d.font_medium())
                        .text_color(match status {
                            ChecklistStatus::InProgress => selected_ink,
                            ChecklistStatus::Done => p.ink_2,
                            ChecklistStatus::Pending => p.ink_3,
                            ChecklistStatus::Failed => p.diff_del_fg,
                        })
                        .child(compact_track_status(status_label)),
                )
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(p.ink_3)
                        .child(format_seconds(active_ms)),
                );

            card = card.child(
                div()
                    .id(ElementId::Name(SharedString::from(step.id)))
                    .px_3()
                    .py_1()
                    .when(idx > 0, |d| d.border_t_1().border_color(p.line))
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .w(px(196.))
                            .flex_shrink_0()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(render_step_indicator(
                                p,
                                idx,
                                status,
                                allow_pulse,
                                self.state.refresh_policy(),
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(1.))
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .when(status == ChecklistStatus::InProgress, |d| {
                                                d.font_medium()
                                            })
                                            .text_color(match status {
                                                ChecklistStatus::InProgress => p.ink_1,
                                                ChecklistStatus::Done
                                                | ChecklistStatus::Pending => p.ink_2,
                                                ChecklistStatus::Failed => p.diff_del_fg,
                                            })
                                            .truncate()
                                            .child(step.title),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .min_w_0()
                                            .child(
                                                svg()
                                                    .path(provider_svg_path(step.provider))
                                                    .size(px(10.))
                                                    .flex_shrink_0()
                                                    .text_color(p.provider_color(step.provider)),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(10.5))
                                                    .text_color(p.ink_3)
                                                    .truncate()
                                                    .child(format!(
                                                        "{} · {}",
                                                        step.owner_name, step.model_name
                                                    )),
                                            ),
                                    ),
                            ),
                    )
                    .child(lane)
                    .child(right_status),
            );
        }

        card
    }

    fn render_tool_calls_section(
        &self,
        p: &OledPalette,
        visible_tools: &[SimulatedToolCall],
        total_tools: usize,
        elapsed_ms: u32,
        selected_ink: gpui_kit::Rgba,
        cx: &mut Context<Self>,
    ) -> Div {
        let hover_bg = p.hover;

        let mut list = surface_card(p, false, px(8.));
        if visible_tools.is_empty() {
            list = list.child(
                div()
                    .px_3()
                    .py_2()
                    .text_size(px(12.))
                    .text_color(p.ink_3)
                    .child("Lead is scoping the task — simulated tool calls appear as workers start."),
            );
        } else {
            for (idx, call) in visible_tools.iter().enumerate() {
                let status = call.status_at(elapsed_ms);
                let expanded = self.state.activity.is_tool_expanded(call.id);
                let tool_id = call.id;
                let tool_elapsed = call.elapsed_ms_at(elapsed_ms);

                let mut row_group = div()
                    .when(idx > 0, |d| d.border_t_1().border_color(p.line))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id(ElementId::Name(SharedString::from(format!(
                                "activity-tool-{tool_id}"
                            ))))
                            .px_3()
                            .py_1()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_1p5()
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover_bg))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, window, cx| {
                                    window.prevent_default();
                                    this.toggle_activity_tool(tool_id, cx);
                                }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .min_w_0()
                                    .child(
                                        svg()
                                            .path(if expanded {
                                                "icons/chevron-down.svg"
                                            } else {
                                                "icons/chevron-right.svg"
                                            })
                                            .size(px(11.5))
                                            .flex_shrink_0()
                                            .text_color(p.ink_3),
                                    )
                                    .child(
                                        svg()
                                            .path(call.kind.icon_path())
                                            .size(px(12.5))
                                            .flex_shrink_0()
                                            .text_color(if status == IntervalStatus::Active {
                                                selected_ink
                                            } else {
                                                p.ink_3
                                            }),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_size(px(11.5))
                                            .font_medium()
                                            .text_color(p.ink_1)
                                            .child(call.kind.label()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(p.ink_2)
                                            .truncate()
                                            .child(call.target),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_size(px(10.5))
                                            .text_color(p.ink_3)
                                            .child(format!("· {}", call.worker_name)),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .when(status == IntervalStatus::Completed, |d| {
                                                d.child(
                                                    svg()
                                                        .path("icons/check.svg")
                                                        .size(px(11.))
                                                        .text_color(p.diff_add_fg),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .when(
                                                        status == IntervalStatus::Active,
                                                        |d| d.font_medium(),
                                                    )
                                                    .text_color(if status == IntervalStatus::Active {
                                                        selected_ink
                                                    } else {
                                                        p.ink_2
                                                    })
                                                    .child(if status == IntervalStatus::Active {
                                                        "Running"
                                                    } else {
                                                        "Done"
                                                    }),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(p.ink_3)
                                            .child(format_seconds(tool_elapsed)),
                                    ),
                            ),
                    );

                if expanded {
                    let summary = if status == IntervalStatus::Active {
                        call.running_summary
                    } else {
                        call.result_summary
                    };
                    let mut output_lines = div().flex().flex_col().gap_0p5();
                    for line in call.mock_output.lines() {
                        output_lines = output_lines.child(
                            div()
                                .text_size(px(11.))
                                .line_height(px(15.))
                                .text_color(p.ink_3)
                                .child(line.to_string()),
                        );
                    }

                    row_group = row_group.child(
                        div()
                            .id(ElementId::Name(SharedString::from(format!(
                                "activity-tool-detail-{tool_id}"
                            ))))
                            .px_3()
                            .py_1p5()
                            .bg(p.bg_0)
                            .border_t_1()
                            .border_color(p.line)
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(p.ink_2)
                                    .child(summary),
                            )
                            .child(output_lines),
                    );
                }

                list = list.child(row_group);
            }
        }

        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_semibold()
                            .text_color(p.ink_1)
                            .child("Simulated tool calls"),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(p.ink_3)
                            .child(format!("{} of {} · click row for mock result", visible_tools.len(), total_tools)),
                    ),
            )
            .child(list)
    }

    fn render_reply_section(
        &self,
        p: &OledPalette,
        selected_ink: gpui_kit::Rgba,
        cx: &mut Context<Self>,
    ) -> Div {
        let activity = &self.state.activity;
        let elapsed = activity.elapsed_ms;
        let is_completed = activity.playback == PlaybackState::Completed;
        let streamed = activity.streamed_reply_text();
        let rad = px(6.);

        let reply_status = if is_completed {
            "Complete"
        } else if elapsed >= 9_200 {
            "Streaming"
        } else if elapsed >= 7_800 {
            "Synthesizing"
        } else {
            "Pending"
        };

        let mut card = surface_card(p, false, px(8.));

        let body_el: AnyElement = if !streamed.is_empty() {
            div()
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(p.ink_1)
                .child(streamed)
                .into_any_element()
        } else if elapsed >= 7_800 {
            div()
                .text_size(px(12.))
                .text_color(p.ink_2)
                .child("Synthesizing worker edits and simulated test output…")
                .into_any_element()
        } else {
            div()
                .text_size(px(12.))
                .text_color(p.ink_3)
                .child("Reply streams here once Lead synthesizes the parallel worker results.")
                .into_any_element()
        };

        card = card.child(div().px_3().py_1p5().child(body_el));

        if is_completed {
            card = card.child(
                div()
                    .px_3()
                    .py_1()
                    .bg(p.bg_0)
                    .border_t_1()
                    .border_color(p.line)
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                svg()
                                    .path("icons/check.svg")
                                    .size(px(11.5))
                                    .text_color(p.diff_add_fg),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.ink_2)
                                    .child("Finished in 12.0s · local simulation"),
                            ),
                    )
                    .child(
                        action_button(
                            "activity-footer-replay",
                            p,
                            ButtonVariant::Secondary,
                            "Replay",
                            px(11.),
                            rad,
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                window.prevent_default();
                                this.restart_activity_playback(cx);
                            }),
                        ),
                    ),
            );
        }

        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_semibold()
                                    .text_color(p.ink_1)
                                    .child("Reply"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        svg()
                                            .path(provider_svg_path(activity.lead_model.provider))
                                            .size(px(11.))
                                            .text_color(p.provider_color(activity.lead_model.provider)),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(p.ink_3)
                                            .child(activity.lead_model.display_name.clone()),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .when(reply_status == "Streaming", |d| d.font_medium())
                            .text_color(if reply_status == "Streaming" {
                                selected_ink
                            } else if is_completed {
                                p.ink_2
                            } else {
                                p.ink_3
                            })
                            .child(reply_status),
                    ),
            )
            .child(card)
    }
}

fn render_step_indicator(
    p: &OledPalette,
    step_idx: usize,
    status: ChecklistStatus,
    animate_pulse: bool,
    refresh: crate::ui::motion::RefreshPolicy,
) -> AnyElement {
    match status {
        ChecklistStatus::Done => div()
            .w(px(15.))
            .h(px(15.))
            .flex_shrink_0()
            .rounded_full()
            .border_1()
            .border_color(p.diff_add_fg)
            .flex()
            .items_center()
            .justify_center()
            .child(
                svg()
                    .path("icons/check.svg")
                    .size(px(9.))
                    .text_color(p.diff_add_fg),
            )
            .into_any_element(),
        ChecklistStatus::InProgress => {
            let dot = |dot_i: usize, phase: f32| -> AnyElement {
                let d = div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "activity-chk-dot-{step_idx}-{dot_i}"
                    ))))
                    .w(px(4.))
                    .h(px(4.))
                    .rounded_full()
                    .bg(p.signal);
                if animate_pulse {
                    d.with_animation(
                        ElementId::Name(SharedString::from(format!(
                            "activity-chk-anim-{step_idx}-{dot_i}"
                        ))),
                        refresh
                            .repeating_animation(Duration::from_millis(CHECKLIST_DOT_PULSE_MS))
                            .with_easing(|t| t),
                        move |el, delta| el.opacity(checklist_dot_pulse_opacity(delta, phase)),
                    )
                    .into_any_element()
                } else {
                    d.opacity(CHECKLIST_DOT_STATIC_OPACITY).into_any_element()
                }
            };
            let [tl, tr, br, bl] = CHECKLIST_DOT_PHASES_CLOCKWISE;
            div()
                .w(px(15.))
                .h(px(15.))
                .flex_shrink_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(2.5))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(2.5))
                        .child(dot(0, tl))
                        .child(dot(1, tr)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(2.5))
                        .child(dot(3, bl))
                        .child(dot(2, br)),
                )
                .into_any_element()
        }
        ChecklistStatus::Pending => div()
            .w(px(15.))
            .h(px(15.))
            .flex_shrink_0()
            .rounded_full()
            .border_1()
            .border_color(p.ink_3)
            .into_any_element(),
        ChecklistStatus::Failed => div()
            .w(px(15.))
            .h(px(15.))
            .flex_shrink_0()
            .rounded_full()
            .border_1()
            .border_color(p.diff_del_fg)
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(9.5))
            .text_color(p.diff_del_fg)
            .child("×")
            .into_any_element(),
    }
}

fn axis_guide(p: &OledPalette, frac: f32) -> Div {
    div()
        .absolute()
        .top(px(3.))
        .bottom(px(3.))
        .left(relative(frac))
        .w(px(1.))
        .bg(p.line)
}

fn compact_track_status(label: &'static str) -> &'static str {
    match label {
        "Editing retry loop" => "Editing",
        "Running timeout suite" => "Testing",
        "Waiting on workers" => "Waiting",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checklist_dot_pulse_uses_single_1200ms_cycle_with_smooth_wrap_and_bounds() {
        assert_eq!(CHECKLIST_DOT_PULSE_MS, 1_200);

        for &phase in &CHECKLIST_DOT_PHASES_CLOCKWISE {
            // Bounds across a dense sweep of one full cycle
            let samples: Vec<f32> = (0..=120)
                .map(|i| checklist_dot_pulse_opacity(i as f32 / 120.0, phase))
                .collect();
            for &a in &samples {
                assert!(
                    (CHECKLIST_DOT_MIN_OPACITY - 1e-5..=CHECKLIST_DOT_MAX_OPACITY + 1e-5)
                        .contains(&a),
                    "opacity {a} out of expected bounds [{CHECKLIST_DOT_MIN_OPACITY}, {CHECKLIST_DOT_MAX_OPACITY}]"
                );
            }

            // Smooth periodic wrap at delta = 0.0 and delta = 1.0
            let start = checklist_dot_pulse_opacity(0.0, phase);
            let end = checklist_dot_pulse_opacity(1.0, phase);
            assert!(
                (start - end).abs() < 1e-5,
                "wrap mismatch for phase {phase}: start={start}, end={end}"
            );

            // Exactly one peak (1.0) at delta == phase and one trough (0.4) half a cycle later
            let at_peak = checklist_dot_pulse_opacity(phase, phase);
            let at_trough = checklist_dot_pulse_opacity((phase + 0.5) % 1.0, phase);
            assert!(
                (at_peak - CHECKLIST_DOT_MAX_OPACITY).abs() < 1e-5,
                "expected peak 1.0 at delta={phase}, got {at_peak}"
            );
            assert!(
                (at_trough - CHECKLIST_DOT_MIN_OPACITY).abs() < 1e-5,
                "expected trough 0.4 half-cycle from delta={phase}, got {at_trough}"
            );
        }
    }

    #[test]
    fn checklist_dot_pulse_staggers_quarter_phases_clockwise() {
        assert_eq!(CHECKLIST_DOT_PHASES_CLOCKWISE, [0.0, 0.25, 0.5, 0.75]);

        // At each quarter cycle, the uniquely brightest dot advances clockwise:
        // top-left (0) -> top-right (1) -> bottom-right (2) -> bottom-left (3).
        for (expected_brightest, &delta) in CHECKLIST_DOT_PHASES_CLOCKWISE.iter().enumerate() {
            let opacities: Vec<f32> = CHECKLIST_DOT_PHASES_CLOCKWISE
                .iter()
                .map(|&phase| checklist_dot_pulse_opacity(delta, phase))
                .collect();
            let (brightest_idx, &max_val) = opacities
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .unwrap();
            assert_eq!(brightest_idx, expected_brightest);
            assert!((max_val - CHECKLIST_DOT_MAX_OPACITY).abs() < 1e-5);

            let opposite_idx = (expected_brightest + 2) % 4;
            assert!((opacities[opposite_idx] - CHECKLIST_DOT_MIN_OPACITY).abs() < 1e-5);
        }
    }
}
