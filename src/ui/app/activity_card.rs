use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::{
    AnyElement, Context, Div, ElementId, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, ParentElement as _, Rgba, SharedString,
    StatefulInteractiveElement as _, Styled, canvas, component::StyledExt as _, div,
    prelude::FluentBuilder as _, px, relative, svg,
};

use super::MuApp;
use crate::ui::activity::{
    IntervalStatus, TimelineTrackBounds, Track, TrackOutcome, TrackRole, format_duration,
    ms_from_track_x,
};
use crate::ui::assets::provider_svg_path;
use crate::ui::live_layer::{above_live, live_text, pulse_sine, scene_pulse};
use crate::ui::palette::{OledPalette, accent_label_ink};

/// Tool rows shown while the list is collapsed.
const COLLAPSED_TOOLS: usize = 2;
/// Tool rows fetched while expanded (the list scrolls inside `EXPANDED_TOOLS_MAX_H`).
const EXPANDED_TOOLS: usize = 40;
const EXPANDED_TOOLS_MAX_H: f32 = 92.0;
/// Agent lanes shown before the lane list scrolls (keeps the run dock short).
const VISIBLE_LANES: usize = 5;
const LANE_ROW_H: f32 = 22.5;
/// One breathing cycle of the live indicators.
const LANE_PULSE_MS: u64 = 1400;

/// How a lane's live indicators behave.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LaneMotion {
    /// Queued, done, failed, or scrubbing: everything flat.
    Still,
    /// Lead is parked waiting for its workers: dim, no pulse.
    Calm,
    /// Agent is thinking/working/running a tool: pulse.
    Pulse,
}

pub(crate) fn lane_motion(
    tone: StatusTone,
    is_lead: bool,
    lead_waits_workers: bool,
    live: bool,
) -> LaneMotion {
    if !live || tone != StatusTone::Active {
        return LaneMotion::Still;
    }
    if is_lead && lead_waits_workers {
        LaneMotion::Calm
    } else {
        LaneMotion::Pulse
    }
}

/// Breathing opacity in `[lo, 1.0]` for animation progress `delta` shifted by `phase`.
pub(crate) fn pulse_opacity(delta: f32, phase: f32, lo: f32) -> f32 {
    let t = (delta + phase).rem_euclid(1.0);
    let w = ((t * std::f32::consts::TAU).sin() * 0.5 + 0.5).clamp(0.0, 1.0);
    lo + (1.0 - lo) * w
}

/// Per-lane phase offset so lanes do not pulse in lockstep.
pub(crate) fn lane_phase(row_idx: usize) -> f32 {
    (row_idx % 6) as f32 * 0.17
}

/// True for the still-open segment at the right edge of the lane.
pub(crate) fn is_live_segment(seg_end_ms: u32, total_ms: u32) -> bool {
    total_ms > 0 && seg_end_ms.saturating_add(2) >= total_ms
}

pub(crate) fn tools_limit(expanded: bool) -> usize {
    if expanded { EXPANDED_TOOLS } else { COLLAPSED_TOOLS }
}

pub(crate) fn show_tools_toggle(expanded: bool, overflow: usize, shown: usize) -> bool {
    overflow > 0 || (expanded && shown > COLLAPSED_TOOLS)
}

pub(crate) fn tools_toggle_label(expanded: bool, overflow: usize) -> String {
    if expanded {
        "Show less".to_string()
    } else {
        format!("Show {overflow} more")
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SegmentGeometry {
    pub(crate) left_frac: f32,
    pub(crate) width_frac: f32,
    pub(crate) left_px: f32,
    pub(crate) width_px: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SegmentTone {
    Queued,
    Thinking,
    Working,
    Tool,
    Approval,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StatusTone {
    Active,
    Done,
    Error,
    Muted,
}

/// Orders track indices with Lead tracks first, then Worker tracks,
/// preserving relative order within each group.
pub(crate) fn ordered_track_indices(tracks: &[Track]) -> Vec<usize> {
    let mut out = Vec::with_capacity(tracks.len());
    for (idx, tr) in tracks.iter().enumerate() {
        if tr.role == TrackRole::Lead {
            out.push(idx);
        }
    }
    for (idx, tr) in tracks.iter().enumerate() {
        if tr.role != TrackRole::Lead {
            out.push(idx);
        }
    }
    out
}

/// Normalizes a seek timestamp: seeking at or past `total_ms` (or on a zero-duration log)
/// returns `None` so the timeline follows live.
pub(crate) fn normalize_seek_ms(raw_ms: u32, total_ms: u32) -> Option<u32> {
    if total_ms == 0 || raw_ms >= total_ms {
        None
    } else {
        Some(raw_ms)
    }
}

/// Playhead position as a normalized `[0.0, 1.0]` fraction across the lane.
pub(crate) fn playhead_fraction(seek_ms: Option<u32>, total_ms: u32) -> f32 {
    if total_ms == 0 {
        return 1.0;
    }
    match seek_ms {
        None => 1.0,
        Some(ms) => (ms as f32 / total_ms as f32).clamp(0.0, 1.0),
    }
}

/// Computes clamped normalized and pixel geometry for a segment bar within a lane.
/// Guaranteed never to return NaN, infinity, negative values, or overflow `lane_width_px`.
pub(crate) fn lane_segment_geometry(
    start_ms: u32,
    end_ms: u32,
    total_ms: u32,
    lane_width_px: f32,
) -> SegmentGeometry {
    let safe_w = if lane_width_px.is_finite() && lane_width_px > 0.0 {
        lane_width_px
    } else {
        0.0
    };
    if total_ms == 0 {
        return SegmentGeometry {
            left_frac: 0.0,
            width_frac: 0.0,
            left_px: 0.0,
            width_px: 0.0,
        };
    }

    let clamped_start = start_ms.min(total_ms);
    let clamped_end = end_ms.min(total_ms).max(clamped_start);
    let total_f = total_ms as f32;
    let left_frac = (clamped_start as f32 / total_f).clamp(0.0, 1.0);
    let end_frac = (clamped_end as f32 / total_f).clamp(left_frac, 1.0);
    let width_frac = (end_frac - left_frac).clamp(0.0, (1.0 - left_frac).max(0.0));

    let left_px = (left_frac * safe_w).clamp(0.0, safe_w);
    let width_px = (width_frac * safe_w).clamp(0.0, (safe_w - left_px).max(0.0));

    SegmentGeometry {
        left_frac,
        width_frac,
        left_px,
        width_px,
    }
}

pub(crate) fn segment_tone(seg_label: &str, outcome: TrackOutcome) -> SegmentTone {
    if matches!(outcome, TrackOutcome::Failed | TrackOutcome::Stopped) {
        return SegmentTone::Error;
    }
    match seg_label {
        "Approval" => SegmentTone::Approval,
        "Tool" => SegmentTone::Tool,
        "Thinking" => SegmentTone::Thinking,
        "Working" => SegmentTone::Working,
        _ => SegmentTone::Queued,
    }
}

fn segment_color(tone: SegmentTone, p: &OledPalette) -> Rgba {
    match tone {
        SegmentTone::Error => p.diff_del_fg,
        SegmentTone::Approval => p.syn_string,
        SegmentTone::Tool => p.syn_type,
        SegmentTone::Thinking => p.syn_keyword,
        SegmentTone::Working => p.signal,
        SegmentTone::Queued => p.line_strong,
    }
}

pub(crate) fn status_tone(
    status: IntervalStatus,
    outcome: TrackOutcome,
    label: &str,
) -> StatusTone {
    if outcome == TrackOutcome::Retrying {
        return StatusTone::Muted;
    }
    if label == "Failed" || label == "Stopped" {
        return StatusTone::Error;
    }
    if status == IntervalStatus::Completed
        && matches!(outcome, TrackOutcome::Failed | TrackOutcome::Stopped)
    {
        return StatusTone::Error;
    }
    match status {
        IntervalStatus::Active => StatusTone::Active,
        IntervalStatus::Completed => StatusTone::Done,
        IntervalStatus::Pending => StatusTone::Muted,
    }
}

fn status_color(tone: StatusTone, p: &OledPalette, selected_ink: Rgba) -> Rgba {
    match tone {
        StatusTone::Error => p.diff_del_fg,
        StatusTone::Active => selected_ink,
        StatusTone::Done => p.ink_2,
        StatusTone::Muted => p.ink_3,
    }
}

/// Number of additional tools not shown in the capped tool list, including dropped tools.
pub(crate) fn overflow_tool_count(
    visible_total_at_ms: usize,
    shown: usize,
    dropped_tools: u32,
) -> usize {
    visible_total_at_ms
        .saturating_sub(shown)
        .saturating_add(dropped_tools as usize)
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

fn render_track_indicator(
    p: &OledPalette,
    tone: StatusTone,
    _track_idx: usize,
    motion: LaneMotion,
    phase: f32,
    animate: bool,
    _refresh: crate::ui::motion::RefreshPolicy,
) -> AnyElement {
    match tone {
        StatusTone::Active => {
            let dot = div().w(px(6.)).h(px(6.)).rounded_full().bg(p.signal);
            let dot = match motion {
                LaneMotion::Pulse if animate => {
                    scene_pulse(pulse_sine(LANE_PULSE_MS, phase, 0.3, 1.0, 0.0), dot)
                }
                LaneMotion::Calm => dot.opacity(0.45).into_any_element(),
                _ => dot.into_any_element(),
            };
            div()
                .w(px(12.))
                .h(px(12.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .child(dot)
                .into_any_element()
        }
        _ => render_static_indicator(p, tone),
    }
}

fn render_static_indicator(p: &OledPalette, tone: StatusTone) -> AnyElement {
    match tone {
        StatusTone::Error => div()
            .w(px(12.))
            .h(px(12.))
            .flex_shrink_0()
            .rounded_full()
            .border_1()
            .border_color(p.diff_del_fg)
            .flex()
            .items_center()
            .justify_center()
            .child(
                svg()
                    .path("icons/close.svg")
                    .size(px(8.5))
                    .text_color(p.diff_del_fg),
            )
            .into_any_element(),
        StatusTone::Done => div()
            .w(px(12.))
            .h(px(12.))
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
                    .size(px(7.5))
                    .text_color(p.diff_add_fg),
            )
            .into_any_element(),
        StatusTone::Active => div()
            .w(px(12.))
            .h(px(12.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .child(div().w(px(6.)).h(px(6.)).rounded_full().bg(p.signal))
            .into_any_element(),
        StatusTone::Muted => div()
            .w(px(12.))
            .h(px(12.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(6.))
                    .h(px(6.))
                    .rounded_full()
                    .border_1()
                    .border_color(p.ink_3),
            )
            .into_any_element(),
    }
}

impl MuApp {
    pub(super) fn toggle_activity_timeline(&mut self, cx: &mut Context<Self>) {
        self.activity.open = !self.activity.open;
        if self.activity.open {
            self.run_dock.tab = super::run_dock::RunDockTab::Activity;
            self.run_dock.folded = false;
        }
        cx.notify();
    }

    fn toggle_activity_tools(&mut self, cx: &mut Context<Self>) {
        self.activity.tools_expanded = !self.activity.tools_expanded;
        let motion = self.motion();
        let live = self
            .activity
            .log(&self.active_session().id)
            .is_some_and(|log| !log.is_finished() && log.seek_ms.is_none());
        self.fluid_transcript.set_activity_tools_expanded(
            self.activity.tools_expanded,
            live,
            std::time::Instant::now(),
            motion,
        );
        cx.notify();
    }

    fn seek_activity_ms(&mut self, ms: Option<u32>, cx: &mut Context<Self>) {
        let sid = self.active_session().id.clone();
        if self.activity.seek(&sid, ms) {
            cx.notify();
        }
    }

    /// Whether the active session has an activity log worth a run-dock tab.
    pub(super) fn has_activity(&self) -> bool {
        self.activity.open
            && self
                .activity
                .log(&self.active_session().id)
                .is_some_and(|log| !log.tracks.is_empty() || !log.tools.is_empty())
    }

    /// Tab summary: (is the run live, elapsed ms).
    pub(super) fn activity_summary(&self) -> Option<(bool, u32)> {
        if !self.has_activity() {
            return None;
        }
        let log = self.activity.log(&self.active_session().id)?;
        Some((!log.is_finished(), log.total_ms()))
    }

    /// Lanes + recent tools, rendered inside the run dock.
    pub(super) fn render_activity_body(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let _area = crate::ui::theme::enter(crate::ui::theme::tokens::Area::Tools);
        if !self.has_activity() {
            return None;
        }
        let sid = self.active_session().id.as_str();
        let log = self.activity.log(sid)?;

        let p = self.palette();
        let hover_bg = p.hover;
        let selected_ink = accent_label_ink(&p);
        let total_ms = log.total_ms();
        let playhead_ms = log
            .seek_ms
            .map(|m| m.min(total_ms))
            .unwrap_or(total_ms);
        let playhead_frac = playhead_fraction(log.seek_ms, total_ms);
        let is_live_finished = log.is_finished() && log.seek_ms.is_none();
        let min_seg_ms = total_ms / 400;
        // Motion only while the run is live, not scrubbing, and ambient pulses are allowed.
        let live = !log.is_finished() && log.seek_ms.is_none();
        let motion_spec = self.motion();
        let animate = live && motion_spec.allow_ambient_pulse();
        let refresh = motion_spec.refresh_policy();
        let lead_waits_workers = live
            && matches!(
                log.lead_wait(),
                Some(crate::ui::activity::LeadWait::Workers(_))
            );
        let tools_expanded = self.activity.tools_expanded;

        let ordered = ordered_track_indices(&log.tracks);
        let mut lanes_box = div()
            .id("activity-lanes-list")
            .flex()
            .flex_col()
            .when(ordered.len() > VISIBLE_LANES, |d| {
                d.max_h(px(LANE_ROW_H * VISIBLE_LANES as f32)).overflow_y_scroll()
            });

        for (row_idx, track_idx) in ordered.into_iter().enumerate() {
            let track = &log.tracks[track_idx];
            let status = log.track_status_at(track_idx, playhead_ms);
            let label = log.label_at(track_idx, playhead_ms);
            let s_tone = status_tone(status, track.outcome, label);
            let lane_mot = lane_motion(
                s_tone,
                track.role == TrackRole::Lead,
                lead_waits_workers,
                live,
            );
            let phase = lane_phase(row_idx);
            let label = if lane_mot == LaneMotion::Calm {
                "Waiting"
            } else {
                label
            };
            let track_ms = log.track_elapsed_ms_at(track_idx, playhead_ms);
            let segments = log.visible_segments(track_idx, min_seg_ms);

            let lane_bounds = Rc::new(Cell::new(None::<TimelineTrackBounds>));
            let lane_bounds_down = lane_bounds.clone();
            let lane_bounds_move = lane_bounds.clone();

            let mut lane = div()
                .id(ElementId::Name(SharedString::from(format!(
                    "activity-lane-{track_idx}"
                ))))
                .relative()
                .flex_1()
                .min_w(px(60.))
                .h(px(18.))
                .rounded(crate::ui::palette::corner(4.))
                .flex()
                .items_center()
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        if let Some(bounds) = lane_bounds_down.get() {
                            let raw_ms = ms_from_track_x(ev.position.x.into(), bounds, total_ms);
                            this.seek_activity_ms(normalize_seek_ms(raw_ms, total_ms), cx);
                        }
                    }),
                )
                .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _window, cx| {
                    if ev.pressed_button != Some(MouseButton::Left) {
                        return;
                    }
                    if let Some(bounds) = lane_bounds_move.get() {
                        let raw_ms = ms_from_track_x(ev.position.x.into(), bounds, total_ms);
                        this.seek_activity_ms(normalize_seek_ms(raw_ms, total_ms), cx);
                    }
                }))
                .child(div().w_full().h(px(7.)).rounded(px(3.)).bg(p.bg_2))
                .child(axis_guide(&p, 0.25))
                .child(axis_guide(&p, 0.50))
                .child(axis_guide(&p, 0.75));

            for seg in &segments {
                let geom = lane_segment_geometry(seg.start_ms, seg.end_ms, total_ms, 1.0);
                if geom.width_frac <= 0.0 {
                    continue;
                }
                let mut tone = segment_tone(seg.label, track.outcome);
                let live_seg = lane_mot != LaneMotion::Still && is_live_segment(seg.end_ms, total_ms);
                // The lead's stretch spent waiting on workers reads as muted, not as a tool.
                if lane_mot == LaneMotion::Calm && live_seg && tone == SegmentTone::Tool {
                    tone = SegmentTone::Queued;
                }
                let fill = segment_color(tone, &p);
                let after_playhead = seg.start_ms > playhead_ms;
                let bar = div()
                    .absolute()
                    .top(px(5.5))
                    .left(relative(geom.left_frac))
                    .w(relative(geom.width_frac))
                    .h(px(7.));
                let paint = move || {
                    div()
                        .size_full()
                        .rounded(px(3.))
                        .bg(fill)
                        .when(after_playhead, |d| d.opacity(0.35))
                };
                let bar = match lane_mot {
                    LaneMotion::Pulse if live_seg && animate => bar.child(scene_pulse(
                        pulse_sine(LANE_PULSE_MS, phase, 0.55, 1.0, 0.0),
                        paint(),
                    )),
                    LaneMotion::Calm if live_seg => bar.child(paint().opacity(0.5)),
                    _ => bar.child(paint()),
                };
                lane = lane.child(bar);
            }

            let playhead = div()
                .absolute()
                .top(px(1.))
                .bottom(px(1.))
                .w(px(1.5))
                .child({
                    let color = if is_live_finished { p.ink_3 } else { p.signal };
                    above_live(
                        ElementId::Name(SharedString::from(format!("activity-playhead-{track_idx}"))),
                        move || div().size_full().bg(color).into_any_element(),
                    )
                });
            let playhead = if playhead_frac >= 0.999 {
                playhead.right(px(0.))
            } else {
                playhead.left(relative(playhead_frac))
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

            let name_color = match s_tone {
                StatusTone::Error => p.diff_del_fg,
                StatusTone::Active => p.ink_1,
                StatusTone::Done | StatusTone::Muted => p.ink_2,
            };

            let label_col = div()
                .w(px(176.))
                .flex_shrink_0()
                .min_w_0()
                .flex()
                .items_center()
                .gap_1p5()
                .child(render_track_indicator(
                    &p,
                    s_tone,
                    track_idx,
                    lane_mot,
                    phase,
                    animate,
                    refresh,
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .flex_shrink_0()
                                .max_w(px(84.))
                                .text_size(crate::ui::theme::ts(11.5))
                                .when(s_tone == StatusTone::Active, |d| d.font_medium())
                                .text_color(name_color)
                                .truncate()
                                .child(track.name.clone()),
                        )
                        .child(
                            svg()
                                .path(provider_svg_path(track.provider))
                                .size(px(9.5))
                                .flex_shrink_0()
                                .text_color(p.provider_color(track.provider)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(crate::ui::theme::ts(10.))
                                .text_color(p.ink_3)
                                .truncate()
                                .child(track.model_name.clone()),
                        ),
                );

            let status_ink = status_color(s_tone, &p, selected_ink);
            let begun = label != "Queued";
            let label = SharedString::from(label);
            let status_text = move || {
                div()
                    .text_size(crate::ui::theme::ts(10.5))
                    .when(s_tone == StatusTone::Active, |d| d.font_medium())
                    .text_color(status_ink)
                    .child(label.clone())
            };
            let status_text = match lane_mot {
                LaneMotion::Pulse if animate => scene_pulse(
                    pulse_sine(LANE_PULSE_MS, phase, 0.65, 1.0, 0.0),
                    status_text(),
                ),
                LaneMotion::Calm => status_text().opacity(0.6).into_any_element(),
                _ => status_text().into_any_element(),
            };

            let track_dur_el: AnyElement = if live && s_tone == StatusTone::Active && begun {
                let snap_at = std::time::Instant::now();
                live_text(
                    ElementId::Name(SharedString::from(format!("activity-track-clock-{track_idx}"))),
                    None,
                    move |_| {
                        let ms = track_ms.saturating_add(snap_at.elapsed().as_millis() as u32);
                        div()
                            .min_w(px(32.))
                            .flex_shrink_0()
                            .text_right()
                            .child(format_duration(ms))
                            .into_any_element()
                    },
                )
                .into_any_element()
            } else {
                // No clock before a worker has begun.
                (if begun { format_duration(track_ms) } else { String::new() }).into_any_element()
            };

            let status_col = div()
                .w(px(92.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_end()
                .gap_1p5()
                .child(status_text)
                .child(
                    div()
                        .text_size(crate::ui::theme::ts(10.))
                        .text_color(p.ink_3)
                        .child(track_dur_el),
                );

            lanes_box = lanes_box.child(
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "activity-track-row-{track_idx}"
                    ))))
                    .px_2p5()
                    .py(px(2.))
                    .when(row_idx > 0, |d| d.border_t_1().border_color(p.line))
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(label_col)
                    .child(lane)
                    .child(status_col),
            );
        }

        let fluid_active = crate::ui::fluid_composer::is_fluid_active(motion_spec);
        let fluid_vis = fluid_active.then(|| {
            self.fluid_transcript.activity_card_visuals(
                &p,
                tools_expanded,
                live,
                std::time::Instant::now(),
                motion_spec,
            )
        });

        let mut card = div()
            .id("activity-timeline-card")
            .when(fluid_active, |d| d.relative())
            .w_full()
            .flex()
            .flex_col()
            .child(lanes_box);

        let visible_tools = log.visible_tools_at(playhead_ms, tools_limit(tools_expanded));
        let visible_total = log.visible_tool_count_at(playhead_ms);
        let overflow = overflow_tool_count(visible_total, visible_tools.len(), log.dropped_tools);

        if !visible_tools.is_empty() || overflow > 0 {
            let fluid_animating_tools_h = fluid_vis.and_then(|vis| {
                if vis.expand_t > 0.005 && vis.expand_t < 0.999 {
                    let collapsed_h = (COLLAPSED_TOOLS as f32) * 22.0;
                    Some(collapsed_h + (EXPANDED_TOOLS_MAX_H - collapsed_h) * vis.expand_t)
                } else {
                    None
                }
            });
            let mut tools_box = div()
                .id("activity-tools-list")
                .flex()
                .flex_col()
                .when_some(fluid_animating_tools_h, |d, h| {
                    d.max_h(px(h)).overflow_hidden()
                })
                .when(fluid_animating_tools_h.is_none() && tools_expanded, |d| {
                    d.max_h(px(EXPANDED_TOOLS_MAX_H)).overflow_y_scroll()
                });

            for (idx, tool) in visible_tools.iter().enumerate() {
                let tool_start_ms = log.rel_ms_of(tool.start);
                let tool_dur = format_duration(log.tool_duration_ms(tool));
                let target_seek = normalize_seek_ms(tool_start_ms, total_ms);

                let tool_dur_el: AnyElement = if live && tool.end.is_none() {
                    let start = tool.start;
                    live_text(
                        ElementId::Name(SharedString::from(format!("activity-tool-clock-{idx}"))),
                        None,
                        move |_| {
                            let ms = start.elapsed().as_millis().min(u32::MAX as u128) as u32;
                            div()
                                .min_w(px(32.))
                                .flex_shrink_0()
                                .text_right()
                                .child(format_duration(ms))
                                .into_any_element()
                        },
                    )
                    .into_any_element()
                } else {
                    tool_dur.into_any_element()
                };

                tools_box = tools_box.child(
                    div()
                        .id(ElementId::Name(SharedString::from(format!(
                            "activity-tool-row-{idx}"
                        ))))
                        .px_2p5()
                        .py(px(2.))
                        .when(idx > 0, |d| d.border_t_1().border_color(p.line))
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
                                cx.stop_propagation();
                                this.seek_activity_ms(target_seek, cx);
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
                                        .path(tool.glyph.icon_path())
                                        .size(px(11.5))
                                        .flex_shrink_0()
                                        .text_color(p.ink_3),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_size(crate::ui::theme::ts(11.))
                                        .font_medium()
                                        .text_color(p.ink_1)
                                        .child(tool.verb.clone()),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(crate::ui::theme::ts(11.))
                                        .text_color(p.ink_2)
                                        .child(tool.target.clone()),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(crate::ui::theme::ts(10.5))
                                .text_color(p.ink_3)
                                .child(tool_dur_el),
                        ),
                );
            }

            card = card.child(
                div()
                    .border_t_1()
                    .border_color(p.line)
                    .flex()
                    .flex_col()
                    .child(tools_box),
            );

            if show_tools_toggle(tools_expanded, overflow, visible_tools.len()) {
                card = card.child(
                    div()
                        .id("activity-tools-toggle")
                        .px_2p5()
                        .py(px(2.))
                        .border_t_1()
                        .border_color(p.line)
                        .text_size(crate::ui::theme::ts(10.5))
                        .text_color(p.ink_3)
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover_bg))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                                this.toggle_activity_tools(cx);
                            }),
                        )
                        .child(tools_toggle_label(tools_expanded, overflow)),
                );
            }
        }

        if let Some(vis) = fluid_vis {
            card = card.children(crate::ui::fluid_transcript::render_tool_progress_bar(
                &p,
                "activity-card",
                vis.progress_layout,
                vis.running_pulse,
                self.fluid_transcript.activity_card_run_clock(self.motion()),
                self.motion(),
            ));
        }

        Some(card.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    use crate::model::Provider;
    use crate::ui::activity::{ActivityLog, MAX_TRACKS, RunEnd};

    fn t(base: Instant, ms: u64) -> Instant {
        base + Duration::from_millis(ms)
    }

    #[test]
    fn lane_segment_geometry_handles_zero_total_and_narrow_or_degenerate_widths() {
        let zero_total = lane_segment_geometry(0, 0, 0, 200.0);
        assert_eq!(zero_total.left_frac, 0.0);
        assert_eq!(zero_total.width_frac, 0.0);
        assert_eq!(zero_total.left_px, 0.0);
        assert_eq!(zero_total.width_px, 0.0);

        // Very narrow widths, zero width, negative width, NaN/Inf width
        for width in [0.0_f32, 0.5, 1.0, 4.0, 60.0, -10.0, f32::NAN, f32::INFINITY] {
            let g = lane_segment_geometry(250, 750, 1_000, width);
            assert!(g.left_frac.is_finite() && g.left_frac >= 0.0 && g.left_frac <= 1.0);
            assert!(g.width_frac.is_finite() && g.width_frac >= 0.0 && g.width_frac <= 1.0);
            assert!(g.left_frac + g.width_frac <= 1.0 + 1e-5);
            assert!(g.left_px.is_finite() && g.left_px >= 0.0);
            assert!(g.width_px.is_finite() && g.width_px >= 0.0);
            if width.is_finite() && width > 0.0 {
                assert!(g.left_px + g.width_px <= width + 1e-4);
            } else {
                assert_eq!(g.left_px, 0.0);
                assert_eq!(g.width_px, 0.0);
            }
        }

        // Inverted or past-end timestamps clamp safely without negative widths
        let inverted = lane_segment_geometry(800, 200, 1_000, 100.0);
        assert_eq!(inverted.width_frac, 0.0);
        assert_eq!(inverted.width_px, 0.0);

        let past_end = lane_segment_geometry(900, 2_000, 1_000, 100.0);
        assert!((past_end.left_frac - 0.9).abs() < 1e-5);
        assert!((past_end.width_frac - 0.1).abs() < 1e-5);
        assert!((past_end.width_px - 10.0).abs() < 1e-4);
    }

    #[test]
    fn normalize_seek_and_playhead_fraction_cover_zero_interior_and_live_edge() {
        assert_eq!(normalize_seek_ms(0, 0), None);
        assert_eq!(normalize_seek_ms(500, 0), None);
        assert_eq!(normalize_seek_ms(0, 1_000), Some(0));
        assert_eq!(normalize_seek_ms(999, 1_000), Some(999));
        assert_eq!(normalize_seek_ms(1_000, 1_000), None);
        assert_eq!(normalize_seek_ms(1_500, 1_000), None);

        assert_eq!(playhead_fraction(None, 0), 1.0);
        assert_eq!(playhead_fraction(Some(0), 0), 1.0);
        assert_eq!(playhead_fraction(None, 1_000), 1.0);
        assert!((playhead_fraction(Some(250), 1_000) - 0.25).abs() < 1e-5);
        assert_eq!(playhead_fraction(Some(2_000), 1_000), 1.0);
    }

    #[test]
    fn ordered_track_indices_places_lead_first_for_single_and_32_tracks() {
        let base = Instant::now();

        // Single track (lead)
        let mut single = ActivityLog::new(base);
        single.stage_started(0, "lead", "Lead", "Opus", Provider::Anthropic, base);
        assert_eq!(ordered_track_indices(&single.tracks), vec![0]);

        // Zero-duration log geometry has no NaN or negative values
        assert_eq!(single.total_ms(), 0);
        for seg in single.visible_segments(0, 0) {
            let g = lane_segment_geometry(seg.start_ms, seg.end_ms, single.total_ms(), 60.0);
            assert!(g.left_frac.is_finite() && g.width_frac >= 0.0);
        }

        // 32 tracks with workers created before lead
        let mut many = ActivityLog::new(base);
        for i in 0..(MAX_TRACKS - 1) {
            many.stage_started(
                i + 1,
                &format!("w-{i}"),
                &format!("Worker {i}"),
                "Sonnet",
                Provider::Anthropic,
                t(base, i as u64 * 10),
            );
        }
        many.stage_started(0, "lead", "Lead", "Opus", Provider::Anthropic, t(base, 500));
        assert_eq!(many.tracks.len(), MAX_TRACKS);

        let ordered = ordered_track_indices(&many.tracks);
        assert_eq!(ordered.len(), MAX_TRACKS);
        assert_eq!(ordered[0], MAX_TRACKS - 1);
        assert_eq!(many.tracks[ordered[0]].role, TrackRole::Lead);
        assert_eq!(ordered[1], 0);
        assert_eq!(ordered[MAX_TRACKS - 1], MAX_TRACKS - 2);
    }

    #[test]
    fn segment_and_status_tones_mark_failed_and_stopped_as_error() {
        assert_eq!(segment_tone("Working", TrackOutcome::Running), SegmentTone::Working);
        assert_eq!(segment_tone("Thinking", TrackOutcome::Done), SegmentTone::Thinking);
        assert_eq!(segment_tone("Tool", TrackOutcome::Done), SegmentTone::Tool);
        assert_eq!(segment_tone("Approval", TrackOutcome::Running), SegmentTone::Approval);
        assert_eq!(segment_tone("Queued", TrackOutcome::Running), SegmentTone::Queued);
        assert_eq!(segment_tone("Working", TrackOutcome::Failed), SegmentTone::Error);
        assert_eq!(segment_tone("Thinking", TrackOutcome::Stopped), SegmentTone::Error);

        assert_eq!(
            status_tone(IntervalStatus::Completed, TrackOutcome::Failed, "Failed"),
            StatusTone::Error
        );
        assert_eq!(
            status_tone(IntervalStatus::Completed, TrackOutcome::Stopped, "Stopped"),
            StatusTone::Error
        );
        assert_eq!(
            status_tone(IntervalStatus::Active, TrackOutcome::Running, "Working"),
            StatusTone::Active
        );
        assert_eq!(
            status_tone(IntervalStatus::Completed, TrackOutcome::Done, "Done"),
            StatusTone::Done
        );
        assert_eq!(
            status_tone(IntervalStatus::Pending, TrackOutcome::Running, "Queued"),
            StatusTone::Muted
        );
    }

    #[test]
    fn lane_motion_pulses_only_live_active_lanes_and_calms_waiting_lead() {
        use StatusTone::*;
        assert_eq!(lane_motion(Active, false, false, true), LaneMotion::Pulse);
        assert_eq!(lane_motion(Active, true, false, true), LaneMotion::Pulse);
        assert_eq!(lane_motion(Active, true, true, true), LaneMotion::Calm);
        // Workers keep pulsing while the lead waits.
        assert_eq!(lane_motion(Active, false, true, true), LaneMotion::Pulse);
        for tone in [Done, Error, Muted] {
            assert_eq!(lane_motion(tone, false, false, true), LaneMotion::Still);
        }
        // Finished or scrubbing: always still.
        assert_eq!(lane_motion(Active, false, false, false), LaneMotion::Still);
    }

    #[test]
    fn pulse_opacity_stays_in_range_and_phases_differ() {
        for i in 0..=20 {
            let d = i as f32 / 20.0;
            let o = pulse_opacity(d, lane_phase(3), 0.3);
            assert!((0.3 - 1e-5..=1.0 + 1e-5).contains(&o));
        }
        assert_ne!(pulse_opacity(0.25, 0.0, 0.3), pulse_opacity(0.25, lane_phase(1), 0.3));
        assert!(is_live_segment(1_000, 1_000));
        assert!(!is_live_segment(500, 1_000));
        assert!(!is_live_segment(0, 0));
    }

    #[test]
    fn tool_list_collapses_to_latest_rows_with_toggle_label() {
        assert_eq!(tools_limit(false), 2);
        assert!(tools_limit(true) > 8);
        assert!(show_tools_toggle(false, 5, 2));
        assert!(!show_tools_toggle(false, 0, 2));
        assert!(show_tools_toggle(true, 0, 5));
        assert!(!show_tools_toggle(true, 0, 2));
        assert_eq!(tools_toggle_label(false, 83), "Show 83 more");
        assert_eq!(tools_toggle_label(true, 83), "Show less");
    }

    #[test]
    fn overflow_tool_count_includes_hidden_and_dropped_tools() {
        assert_eq!(overflow_tool_count(0, 0, 0), 0);
        assert_eq!(overflow_tool_count(5, 5, 0), 0);
        assert_eq!(overflow_tool_count(12, 8, 0), 4);
        assert_eq!(overflow_tool_count(8, 8, 3), 3);
        assert_eq!(overflow_tool_count(15, 8, 5), 12);
    }

    #[test]
    fn zero_duration_finished_log_produces_valid_readouts() {
        let base = Instant::now();
        let mut log = ActivityLog::new(base);
        log.stage_started(0, "lead", "Lead", "Opus", Provider::Anthropic, base);
        log.finish(RunEnd::Stopped, base);

        assert_eq!(log.total_ms(), 0);
        assert_eq!(log.label_at(0, 0), "Stopped");
        assert_eq!(log.track_elapsed_ms_at(0, 0), 0);
        assert_eq!(
            status_tone(log.track_status_at(0, 0), log.tracks[0].outcome, log.label_at(0, 0)),
            StatusTone::Error
        );
    }
}
