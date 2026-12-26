use std::time::{Duration, Instant};

use chrono::{DateTime, Local, NaiveDate};
use gpui_kit::{
    AnyElement, Context, Div, ElementId, InteractiveElement as _,
    IntoElement, KeyDownEvent, MouseButton, ParentElement as _, Pixels, Point, Rgba, SharedString,
    Stateful, StatefulInteractiveElement as _, Styled,
    component::{Sizable as _, StyledExt as _, input::Input, scroll::ScrollableElement as _},
    div, point, prelude::FluentBuilder as _, px, relative, svg,
};

use super::{MuApp, project_filter::in_project};
use crate::config::AnimationFeel;
use crate::model::{Provider, Session, SessionStatus};
use crate::ui::fluid_controls::{lerp_rgba, transparent_of};
use crate::ui::live_layer::{pulse_sine, scene_pulse};
use crate::ui::motion::{
    MotionSpec, bounds_capture_canvas, render_sliding_highlight,
};
use crate::ui::palette::OledPalette;
use crate::ui::primitives::{
    ButtonVariant, action_button_colors, action_button_fluid, surface_card,
};
use super::rail_rows::{RailItem, RailLook, RailRow, RailRows};

/// How far a child row's text stands in from its parent's.
const CHILD_INDENT_PX: f32 = 14.;

pub const DATE_GROUP_HEADINGS: [&str; 3] = ["Today", "Yesterday", "Earlier"];
pub const FILTER_SLIDE_FLUID_MS: u64 = 220;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SessionFilter {
    #[default]
    All,
    Pinned,
}

impl SessionFilter {
    pub fn all() -> [SessionFilter; 2] {
        [SessionFilter::All, SessionFilter::Pinned]
    }

    pub fn label(self) -> &'static str {
        match self {
            SessionFilter::All => "All",
            SessionFilter::Pinned => "Pinned",
        }
    }
}

/// How long the Chat / Code highlight takes to slide over.
pub(super) fn side_slide_duration(motion: MotionSpec) -> Duration {
    if motion.is_reduced() || motion.feel() == AnimationFeel::Instant {
        return Duration::ZERO;
    }
    crate::ui::motion::ms(FILTER_SLIDE_FLUID_MS)
}

/// Per-session active emphasis tracks (`0.0` inactive -> `1.0` active) paced with
/// `SLIDING_HIGHLIGHT_FLUID_MS` (200ms) in Fluid and snapping in Instant/reduced.
#[derive(Debug, Clone, Default)]
pub(super) struct SessionEmphasisTracks {
    tracks: std::collections::HashMap<String, crate::ui::fluid_composer::FluidScalarTrack>,
}

impl SessionEmphasisTracks {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn clear(&mut self) {
        self.tracks.clear();
    }

    pub(super) fn sample_or_sync(
        &mut self,
        session_id: &str,
        active: bool,
        now: Instant,
        motion: MotionSpec,
    ) -> f32 {
        let target = if active { 1.0 } else { 0.0 };
        let fluid = crate::ui::fluid_composer::is_fluid_active(motion);
        if !fluid {
            if let Some(track) = self.tracks.get_mut(session_id) {
                track.snap_to(target);
            }
            return target;
        }
        if let Some(track) = self.tracks.get_mut(session_id) {
            if (track.target() - target).abs() > 1e-4 {
                track.set(
                    target,
                    now,
                    crate::ui::motion::SLIDING_HIGHLIGHT_FLUID_MS,
                    true,
                );
            }
            track.sample(now, true).clamp(0.0, 1.0)
        } else {
            self.tracks.insert(
                session_id.to_string(),
                crate::ui::fluid_composer::FluidScalarTrack::settled(target),
            );
            target
        }
    }

    pub(super) fn retain_ids<'a, I>(&mut self, visible_ids: I)
    where
        I: IntoIterator<Item = &'a str>,
    {
        let keep: std::collections::HashSet<&str> = visible_ids.into_iter().collect();
        self.tracks.retain(|id, _| keep.contains(id.as_str()));
    }

    pub(super) fn is_animating(&self, now: Instant, motion: MotionSpec) -> bool {
        if !crate::ui::fluid_composer::is_fluid_active(motion) {
            return false;
        }
        self.tracks.values().any(|t| t.is_animating(now, true))
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct SessionActiveToneVisuals {
    pub(super) title_color: Rgba,
    pub(super) subtitle_color: Rgba,
    pub(super) pin_icon_color: Rgba,
    pub(super) provider_icon_opacity: f32,
}

pub(super) fn compute_session_active_tones(
    p: &OledPalette,
    selected_ink: Rgba,
    selected_t: f32,
    row_hover_t: f32,
    is_act: bool,
    is_pinned: bool,
    is_archived: bool,
    fluid: bool,
) -> SessionActiveToneVisuals {
    let s = if fluid {
        selected_t.clamp(0.0, 1.0)
    } else if is_act {
        1.0
    } else {
        0.0
    };
    let h = row_hover_t.clamp(0.0, 1.0);
    let title_color = if is_archived {
        p.ink_3
    } else if fluid {
        let inactive_title = lerp_rgba(p.ink_2, p.ink_1, h * 0.55);
        lerp_rgba(inactive_title, p.ui.active.unwrap_or(p.ink_1), s)
    } else if is_act {
        p.ui.active.unwrap_or(p.ink_1)
    } else {
        p.ink_2
    };
    let subtitle_color = if fluid && !is_archived {
        lerp_rgba(p.ink_3, p.ink_2, (s * 0.28 + h * 0.18).min(0.35))
    } else {
        p.ink_3
    };
    let pin_icon_color = if is_pinned {
        selected_ink
    } else {
        lerp_rgba(p.ink_3, p.ink_2, s)
    };
    let provider_icon_opacity = 0.65 + 0.30 * s;

    SessionActiveToneVisuals {
        title_color,
        subtitle_color,
        pin_icon_color,
        provider_icon_opacity,
    }
}

#[derive(Debug, Clone)]
pub struct SessionSection<'a> {
    pub heading: &'static str,
    pub is_pinned_group: bool,
    pub sessions: Vec<(usize, &'a Session)>,
}

pub fn date_group_heading(updated_at: DateTime<Local>, today: NaiveDate) -> &'static str {
    let date = updated_at.date_naive();
    if date >= today {
        "Today"
    } else if today.pred_opt() == Some(date) {
        "Yesterday"
    } else {
        "Earlier"
    }
}

pub fn session_matches_query(session: &Session, query_lower: &str) -> bool {
    if query_lower.is_empty() {
        return true;
    }
    session.title.to_lowercase().contains(query_lower)
        || session.project_name().to_lowercase().contains(query_lower)
        || session.branch.to_lowercase().contains(query_lower)
}

/// Resolves a session's current index by its stable `id`, returning `None` if it was
/// deleted since render (never falling back to a stale row index).
pub fn resolve_session_index_by_id(sessions: &[Session], id: &str) -> Option<usize> {
    sessions.iter().position(|s| s.id == id)
}

/// Returns ordered, deduplicated session sections for the left Sessions rail.
/// Pinned sessions always appear in a top "Pinned" section in stable `sessions` order.
/// Unpinned sessions are grouped into Today / Yesterday / Earlier by `updated_at`,
/// preserving their original relative order inside each group. Empty groups are omitted.
pub fn visible_session_sections<'a>(
    sessions: &'a [Session],
    filter: SessionFilter,
    search_query: &str,
    today: NaiveDate,
) -> Vec<SessionSection<'a>> {
    let query_lower = search_query.trim().to_lowercase();

    let pinned: Vec<(usize, &'a Session)> = sessions
        .iter()
        .enumerate()
        .filter(|(_, s)| s.pinned && session_matches_query(s, &query_lower))
        .collect();

    let mut sections = Vec::new();
    if !pinned.is_empty() {
        sections.push(SessionSection {
            heading: "Pinned",
            is_pinned_group: true,
            sessions: pinned,
        });
    }

    if filter == SessionFilter::Pinned {
        return sections;
    }

    for heading in DATE_GROUP_HEADINGS {
        let group_items: Vec<(usize, &'a Session)> = sessions
            .iter()
            .enumerate()
            .filter(|(_, s)| {
                !s.pinned
                    && date_group_heading(s.updated_at, today) == heading
                    && session_matches_query(s, &query_lower)
            })
            .collect();
        if !group_items.is_empty() {
            sections.push(SessionSection {
                heading,
                is_pinned_group: false,
                sessions: group_items,
            });
        }
    }

    sections
}

/// Moves the sessions at work out of their groups into one above all others, also above the pinned.
pub fn running_first<'a>(sections: &mut Vec<SessionSection<'a>>, is_live: impl Fn(&Session) -> bool) {
    let mut live = Vec::new();
    for section in sections.iter_mut() {
        section.sessions.retain(|row| {
            let at_work = is_live(row.1);
            if at_work {
                live.push(*row);
            }
            !at_work
        });
    }
    live.sort_by_key(|row| row.0);
    sections.retain(|s| !s.sessions.is_empty());
    if !live.is_empty() {
        sections.insert(0, SessionSection { heading: "Running", is_pinned_group: false, sessions: live });
    }
}

/// Which sessions finished and were not left since: their dot stays green until the user has moved on.
#[derive(Default)]
pub struct Finished {
    live: std::collections::HashSet<String>,
    done: std::collections::HashSet<String>,
    open: String,
}

impl Finished {
    pub fn has(&self, id: &str) -> bool {
        self.done.contains(id)
    }

    /// Compares with what was seen last. `sessions` are id, at work, finished (not stopped).
    fn update<'a>(&mut self, open: &str, sessions: impl Iterator<Item = (&'a str, bool, bool)>) {
        if self.open != open {
            self.done.remove(&self.open);
            self.open = open.to_string();
        }
        let before = std::mem::take(&mut self.live);
        for (id, live, finished) in sessions {
            if live {
                self.done.remove(id);
                self.live.insert(id.to_string());
            } else if finished && before.contains(id) {
                self.done.insert(id.to_string());
            }
        }
    }
}

/// One row of the rail. A child row belongs to the parent row above it.
pub struct RailEntry<'a> {
    pub idx: usize,
    pub session: &'a Session,
    pub child: bool,
    /// Under a folded parent: not listed, only drawn while it closes.
    pub folded_away: bool,
    /// A sibling is listed below: the line that ties them together goes on.
    pub joins_below: bool,
    /// The sessions listed under this one, folded away or not.
    pub children: Vec<&'a Session>,
}

/// The key of a child row in `MuApp::folds`.
pub(super) fn row_fold(session_id: &str) -> String {
    format!("sess-{session_id}")
}

/// Lists each child right under its parent, where the family's newest member stood. A child whose
/// parent isn't in `sections` (archived, filtered out) or that is pinned on its own is an ordinary
/// row. Folding a parent hides its children, except the open session; `unfold` shows them all (search).
pub fn nest_sections<'a>(
    sections: Vec<SessionSection<'a>>,
    active_idx: usize,
    unfold: bool,
) -> Vec<(&'static str, bool, Vec<RailEntry<'a>>)> {
    let shown: std::collections::HashMap<&str, (usize, &Session)> =
        sections.iter().flat_map(|s| &s.sessions).map(|(i, s)| (s.id.as_str(), (*i, *s))).collect();
    let parent_of = |s: &Session| {
        let parent = shown.get(s.parent_id.as_deref()?).copied()?;
        (parent.1.parent_id.is_none() && (!s.pinned || parent.1.pinned)).then_some(parent)
    };
    let mut families: std::collections::HashMap<&str, Vec<(usize, &'a Session)>> = Default::default();
    for (i, s) in sections.iter().flat_map(|s| &s.sessions) {
        if let Some((_, parent)) = parent_of(s) {
            families.entry(parent.id.as_str()).or_default().push((*i, s));
        }
    }
    let mut placed = std::collections::HashSet::new();
    let mut out = Vec::new();
    for section in &sections {
        let mut rows = Vec::new();
        for &(i, s) in &section.sessions {
            let (idx, session) = parent_of(s).unwrap_or((i, s));
            if !placed.insert(idx) {
                continue;
            }
            let children = families.remove(session.id.as_str()).unwrap_or_default();
            rows.push(RailEntry { idx, session, child: false, folded_away: false, joins_below: false, children: children.iter().map(|c| c.1).collect() });
            let open = unfold || !session.children_folded;
            let away: Vec<bool> = children.iter().map(|c| !open && c.0 != active_idx).collect();
            rows.extend(children.into_iter().enumerate().map(|(at, (idx, session))| RailEntry {
                idx,
                session,
                child: true,
                folded_away: away[at],
                joins_below: away[at + 1..].iter().any(|a| !a || away[at]),
                children: Vec::new(),
            }));
        }
        if !rows.is_empty() {
            out.push((section.heading, section.is_pinned_group, rows));
        }
    }
    out
}

fn srgb_to_linear(channel: f32) -> f32 {
    if channel <= 0.04045 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}

fn relative_luminance(c: Rgba) -> f32 {
    0.2126 * srgb_to_linear(c.r) + 0.7152 * srgb_to_linear(c.g) + 0.0722 * srgb_to_linear(c.b)
}

fn blend_over(fg: Rgba, bg: Rgba) -> Rgba {
    let a = fg.a.clamp(0.0, 1.0);
    Rgba {
        r: fg.r * a + bg.r * (1.0 - a),
        g: fg.g * a + bg.g * (1.0 - a),
        b: fg.b * a + bg.b * (1.0 - a),
        a: 1.0,
    }
}

fn wcag_contrast(fg: Rgba, bg: Rgba) -> f32 {
    let l1 = relative_luminance(fg);
    let l2 = relative_luminance(bg);
    let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}

/// Returns a legible foreground ink (>= 4.5:1) for accent-tinted labels and pinned stars
/// across all four surface themes (Void, Obsidian, Midnight, Paper) and all accent swatches.
fn accent_label_ink(p: &OledPalette) -> Rgba {
    let tinted_bg_0 = blend_over(p.signal_soft, p.bg_0);
    let tinted_bg_2 = blend_over(p.signal_soft, p.bg_2);
    if !p.is_light
        && wcag_contrast(p.signal, tinted_bg_0) >= 4.5
        && wcag_contrast(p.signal, tinted_bg_2) >= 4.5
        && wcag_contrast(p.signal, p.bg_2) >= 4.5
    {
        p.signal
    } else if p.is_light
        && wcag_contrast(p.signal, tinted_bg_0) >= 4.5
        && wcag_contrast(p.signal, tinted_bg_2) >= 4.5
    {
        p.signal
    } else {
        p.ink_1
    }
}

/// Where a child's row stands in what it takes of the list: further in, below the gap to the row above.
pub(super) fn child_inset(m: &crate::ui::layout::LayoutDensityMetrics) -> Point<Pixels> {
    point(px(m.session_row_pl + CHILD_INDENT_PX), px(m.session_item_gap))
}

impl MuApp {
    pub(super) fn set_session_filter(&mut self, filter: SessionFilter, cx: &mut Context<Self>) {
        self.session_filter = filter;
        cx.notify();
    }

    /// One quiet line under the search: All / Pinned, and on the Code side whose sessions to show.
    pub(super) fn render_session_filter_bar(&self, p: &OledPalette, cx: &mut Context<Self>) -> Stateful<Div> {
        let on_chat = self.active_session().chat;
        let project = self.project_filter_key();
        let pinned_count = self
            .sessions
            .iter()
            .filter(|s| s.pinned && s.chat == on_chat && in_project(s, project.as_deref()))
            .count();
        let metrics = self.density_metrics();
        let interactive = !self.has_modal_overlay_open();
        let tabs = SessionFilter::all().map(|filter| {
            let active = self.session_filter == filter;
            let (id, count) = match filter {
                SessionFilter::All => ("sessions-filter-all", 0),
                SessionFilter::Pinned => ("sessions-filter-pinned", pinned_count),
            };
            let label = if count > 0 { format!("{} {count}", filter.label()) } else { filter.label().to_string() };
            crate::ui::a11y::a11y_tab(div().id(id), p.signal, label.clone(), active, interactive)
                .flex_shrink_0()
                .h_full()
                .px(px(8.))
                .rounded(self.inner_rad())
                .flex()
                .items_center()
                .cursor_pointer()
                .text_size(self.fs(11.5))
                .text_color(if active { p.ink_1 } else { p.ink_2 })
                .when(active, |d| d.font_medium().bg(p.bg_2))
                .when(!active, |d| d.hover(|s| s.bg(p.hover)))
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.has_modal_overlay_open() {
                        this.set_session_filter(filter, cx);
                    }
                }))
                .child(label)
        });

        div()
            .id("sessions-filter-bar")
            .w_full()
            .px(px(metrics.rail_header_px))
            .pb(px(metrics.rail_header_pb))
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(24.))
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .children(tabs)
                    .children(self.render_project_filter(p, cx)),
            )
    }

    /// At work, or waiting for the user in the middle of it.
    fn session_is_live(&self, s: &Session) -> bool {
        self.active_runs.contains_key(&s.id)
            || self.pending_questions.contains_key(&s.id)
            || matches!(s.status, SessionStatus::Running | SessionStatus::NeedsApproval)
    }

    pub(super) fn track_finished(&mut self) {
        let mut finished = std::mem::take(&mut self.finished);
        let sessions = self.sessions.iter().map(|s| (s.id.as_str(), self.session_is_live(s), s.status == SessionStatus::Done));
        finished.update(&self.active_session().id, sessions);
        self.finished = finished;
    }

    /// What the rail lists, top to bottom: its heading, whether that is the pinned group, the rows.
    pub(super) fn rail_sections(
        &self,
        filter: SessionFilter,
        search_q: &str,
    ) -> Vec<(&'static str, bool, Vec<RailEntry<'_>>)> {
        let today = Local::now().date_naive();
        let mut sections = visible_session_sections(&self.sessions, filter, search_q, today);
        // One side of the Chat / Code switch at a time; a search looks through both.
        if search_q.is_empty() {
            let on_chat = self.active_session().chat;
            for section in &mut sections {
                section.sessions.retain(|(_, s)| s.chat == on_chat);
            }
        }
        let project = self.project_filter_key();
        for section in &mut sections {
            section.sessions.retain(|(idx, s)| {
                in_project(s, project.as_deref())
                    && (!s.archived
                        || self.show_archived
                        || *idx == self.active_session_idx
                        || self.session_is_live(s))
            });
        }
        running_first(&mut sections, |s| self.session_is_live(s));
        nest_sections(sections, self.active_session_idx, !search_q.is_empty())
    }

    pub(super) fn render_session_list(
        &self,
        p: &OledPalette,
        rad: Pixels,
        search_q: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let filtered_sections = self.rail_sections(self.session_filter, search_q);
        let motion = self.motion();
        let fluid = self.fluid_motion_active();
        let active_filter = self.session_filter;
        let metrics = self.density_metrics();

        let mut scroll = div()
            .id("sessions-scroll")
            .flex_1()
            .overflow_y_scrollbar()
            .px(px(metrics.session_list_px))
            .pb(px(metrics.session_list_pb))
            .flex()
            .flex_col()
            .gap(px(metrics.session_group_gap));

        if filtered_sections.is_empty() {
            self.session_highlight.borrow_mut().clear();
            self.session_emphasis.borrow_mut().clear();
            if active_filter == SessionFilter::Pinned {
                let title = if search_q.is_empty() {
                    "No pinned sessions"
                } else {
                    "No matching pinned sessions"
                };
                let subtitle = if search_q.is_empty() {
                    "Star any session to keep it at the top."
                } else {
                    "Try clearing the search or switch back to All."
                };
                scroll = scroll.child(
                    surface_card(p, false, rad)
                        .id("sessions-pinned-empty")
                        .px(px(10.))
                        .py(px(12.))
                        .items_start()
                        .gap(px(6.))
                        .child(
                            svg()
                                .path("icons/star.svg")
                                .size(px(14.))
                                .text_color(p.ink_3),
                        )
                        .child(
                            div()
                                .text_size(self.fs(12.5))
                                .font_medium()
                                .text_color(p.ink_1)
                                .child(title),
                        )
                        .child(
                            div()
                                .text_size(self.fs(11.5))
                                .text_color(p.ink_3)
                                .child(subtitle),
                        )
                        .child({
                            let (btn_base, _, _, btn_hover) =
                                action_button_colors(p, ButtonVariant::Secondary);
                            let (show_all_vis, _, _) = self.fluid_control_visuals(
                                "sessions-show-all-btn",
                                btn_base,
                                btn_hover,
                            );
                            self.attach_fluid_control(
                                action_button_fluid(
                                    "sessions-show-all-btn",
                                    p,
                                    ButtonVariant::Secondary,
                                    "Show all",
                                    self.fs(11.5),
                                    crate::ui::palette::corner(5.),
                                    fluid,
                                ),
                                "sessions-show-all-btn",
                                show_all_vis,
                                cx,
                            )
                            .mt(px(2.))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    window.prevent_default();
                                    this.set_session_filter(SessionFilter::All, cx);
                                }),
                            )
                        }),
                );
            } else {
                scroll = scroll.child(
                    div()
                        .w_full()
                        .py_8()
                        .px_3()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .text_size(self.fs(12.))
                                .text_color(if search_q.is_empty() { p.ink_2 } else { p.ink_3 })
                                .child(match self.project_filter_name() {
                                    _ if !search_q.is_empty() => "No matching sessions".to_string(),
                                    Some(name) => format!("No sessions in {name}"),
                                    None => "No sessions yet".to_string(),
                                }),
                        )
                        .when(search_q.is_empty(), |d| {
                            d.child(
                                div()
                                    .text_size(self.fs(11.))
                                    .text_color(p.ink_3)
                                    .text_center()
                                    .child("Send a prompt to start one."),
                            )
                        }),
                );
            }
            return scroll.into_any_element();
        }

        let visible_active_id = filtered_sections
            .iter()
            .flat_map(|(_, _, rows)| rows.iter())
            .find(|r| r.idx == self.active_session_idx)
            .map(|r| r.session.id.clone());

        let now = Instant::now();
        let (highlight_rect, container_cell, active_row_cell) = {
            let mut hl = self.session_highlight.borrow_mut();
            let rect = hl.sync_and_sample(visible_active_id.as_ref(), now, motion);
            (rect, hl.container_cell(), hl.active_row_cell())
        };
        {
            let mut emphasis = self.session_emphasis.borrow_mut();
            emphasis.retain_ids(
                filtered_sections
                    .iter()
                    .flat_map(|(_, _, rows)| rows.iter().map(|r| r.session.id.as_str())),
            );
        }

        let mut list_content = div()
            .relative()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(metrics.session_group_gap))
            .child(bounds_capture_canvas(container_cell))
            .when_some(highlight_rect, |d, rect| {
                d.child(render_sliding_highlight(
                    rect,
                    p.ui.selected.unwrap_or(p.bg_2),
                    None,
                    p.signal,
                    f32::from(rad),
                ))
            });

        let items = self.rail_items(filtered_sections, !search_q.is_empty(), now, motion);
        let look = RailLook { p: *p, rad, searching: !search_q.is_empty(), unmeasured: highlight_rect.is_none() };
        list_content = list_content.child(RailRows::new(cx.entity(), items, look, active_row_cell));
        scroll.child(list_content).into_any_element()
    }

    /// The headings and rows of `sections`, with everything that animates sampled for this frame.
    fn rail_items(
        &self,
        sections: Vec<(&'static str, bool, Vec<RailEntry<'_>>)>,
        searching: bool,
        now: Instant,
        motion: MotionSpec,
    ) -> Vec<RailItem> {
        let mut folds = self.folds.borrow_mut();
        let mut emphasis = self.session_emphasis.borrow_mut();
        let mut items = Vec::new();
        for (text, pinned, rows) in sections {
            items.push(RailItem::Heading { text, pinned, count: rows.iter().filter(|r| !r.child).count() });
            for RailEntry { idx, session: s, child, folded_away, joins_below, children } in rows {
                let shown_t = if child { folds.sample(&row_fold(&s.id), !folded_away, now, motion) } else { 1. };
                if shown_t <= 0. {
                    continue;
                }
                let folded = !children.is_empty() && s.children_folded && !searching;
                let renaming = self.renaming_session.as_deref() == Some(s.id.as_str());
                let turn_t = if children.is_empty() { 1. } else { folds.sample(&format!("arrow-{}", s.id), !folded, now, motion) };
                items.push(RailItem::Row(RailRow {
                    idx,
                    child,
                    joins_below,
                    kids: children.len(),
                    fold_button: !children.is_empty() && !searching && !renaming && s.title != "Naming…",
                    odd: renaming || s.title.contains('\n'),
                    // Folded children that work or wait still show, on the parent's count.
                    kids_wait: folded && children.iter().any(|c| c.pending_approval.is_some() || self.pending_questions.contains_key(&c.id)),
                    kids_run: folded && children.iter().any(|c| self.active_runs.contains_key(&c.id)),
                    shown_t,
                    turn_t,
                    selected_t: emphasis.sample_or_sync(&s.id, idx == self.active_session_idx, now, motion),
                }));
            }
        }
        items
    }

    pub(super) fn render_rail_heading(&self, text: &str, pinned: bool, count: usize, p: &OledPalette) -> Div {
        let selected_ink = accent_label_ink(p);
        let heading = if pinned {
            div()
                .px(px(8.))
                .pt(px(2.))
                .pb(px(2.))
                .flex()
                .items_center()
                .justify_between()
                .gap_1p5()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .min_w_0()
                        .child(
                            svg()
                                .path("icons/star-fill.svg")
                                .size(px(10.5))
                                .flex_shrink_0()
                                .text_color(selected_ink),
                        )
                        .child(
                            crate::ui::primitives::section_label(
                                p,
                                text.to_uppercase(),
                            )
                            .text_size(self.fs(10.5))
                            .truncate(),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(self.fs(11.))
                        .text_color(p.ink_3)
                        .child(count.to_string()),
                )
        } else {
            crate::ui::primitives::section_label(p, text.to_uppercase())
                .px(px(8.))
                .pt(px(2.))
                .pb(px(2.))
                .text_size(self.fs(10.5))
        };
        heading.w_full()
    }

    /// One row of the list; a child with the line that ties it to its parent.
    pub(super) fn render_rail_row(&self, row: &RailRow, look: &RailLook, cx: &mut Context<Self>) -> AnyElement {
        let RailRow { idx, child, joins_below, kids, fold_button, turn_t, selected_t, .. } = *row;
        let (p, rad) = (&look.p, look.rad);
        let s = &self.sessions[idx];
        let selected_ink = accent_label_ink(p);
        let hover_bg = p.hover;
        let motion = self.motion();
        let fluid = self.fluid_motion_active();
        let transparent_hover = transparent_of(hover_bg);
        let metrics = self.density_metrics();
        let kids_dot = if row.kids_wait {
            Some(p.warn_fg)
        } else if row.kids_run {
            Some(p.signal)
        } else {
            None
        };
        let is_act = idx == self.active_session_idx;
        let pre_measure_selected = look.unmeasured && is_act;
        let is_pinned = s.pinned;
        let is_archived = s.archived;
        let is_renaming = self.renaming_session.as_deref() == Some(s.id.as_str());
        // An agent question is blocking the run on the user, like a pending approval.
        let needs_answer = self.pending_questions.contains_key(&s.id);
        let is_live = self.session_is_live(s);
        let folded = kids > 0 && s.children_folded && !look.searching;
        let kids_color = kids_dot.unwrap_or(p.ink_3);
        // An open parent shows its actions, which leaves its title little room.
        let hide_age = is_act && kids > 0;
        let stopped = !is_live && s.interrupted == crate::model::Interrupted::Ask;
        let waits = needs_answer || stopped || s.pending_approval.is_some() || s.status == SessionStatus::NeedsApproval;
        // Working pulses; waiting for the user, finished and failed stand still.
        let light = if waits {
            Some(p.warn_fg)
        } else if is_live {
            Some(p.signal)
        } else if !self.finished.has(&s.id) {
            None
        } else if matches!(s.entries.last(), Some(crate::model::FlightEntry::SystemNote { is_error: true, .. })) {
            Some(p.diff_del_fg)
        } else {
            Some(p.diff_add_fg)
        };
        let proj = s.project_name();
        let subtitle = if s.has_folder() {
            format!("{proj} / {}", s.branch)
        } else {
            proj
        };
        let age = s.relative_age_label();
        let providers: Vec<Provider> =
            s.nodes.iter().take(3).map(|n| n.model.provider).collect();
        let row_key = SharedString::from(format!("sess-{}", s.id));
        let row_group = SharedString::from(format!("sess-row-{}", s.id));
        let row_base_bg = if pre_measure_selected {
            p.bg_2
        } else {
            transparent_hover
        };
        let row_hover_bg = if is_act { row_base_bg } else { hover_bg };
        let (row_vis, row_h, _) =
            self.fluid_control_visuals(row_key.as_ref(), row_base_bg, row_hover_bg);
        let row_tones = compute_session_active_tones(
            p,
            selected_ink,
            selected_t,
            row_h,
            is_act,
            is_pinned,
            is_archived,
            fluid,
        );
        let pin_icon_color = row_tones.pin_icon_color;
        let pin_key = SharedString::from(format!("sess-pin-{}", s.id));
        let pin_base_bg = if is_pinned && !is_act {
            p.signal_soft
        } else {
            transparent_hover
        };
        let (pin_vis, _, _) =
            self.fluid_control_visuals(pin_key.as_ref(), pin_base_bg, hover_bg);

        let row =
            self.attach_fluid_control(
                div()
                    .id(ElementId::Name(row_key.clone()))
                    .group(row_group.clone())
                    .relative()
                    .w_full()
                    .pl(px(if child { 9. } else { metrics.session_row_pl }))
                    .pr(px(metrics.session_row_pr))
                    .py(px(metrics.session_row_py * crate::ui::theme::row_share() * if child { 0.4 } else { 1. }))
                    .rounded(rad)
                    .bg(row_base_bg)
                    .cursor_pointer()
                    .when(!fluid && !is_act, |d| {
                        d.hover(move |st| st.bg(row_hover_bg))
                    }),
                row_key,
                row_vis,
                cx,
            )
                .on_mouse_down(MouseButton::Left, {
                    let select_id = s.id.clone();
                    cx.listener(move |this, _, _, cx| {
                        this.select_session_by_id(&select_id, cx);
                    })
                })
                .flex()
                .flex_col()
                .gap(px(metrics.session_row_inner_gap))
                .when(crate::ui::theme::flag(crate::ui::theme::tokens::Area::Sidebar, crate::ui::theme::tokens::Role::Dividers) == Some(true), |d| {
                    d.child(div().absolute().left(px(8.)).right(px(8.)).bottom_0().h(px(1.)).bg(p.line))
                })
                // Fallback 2.5px left indicator pill before the first highlight measurement
                .when(pre_measure_selected, |d| {
                    d.child(
                        div()
                            .absolute()
                            .left(px(0.))
                            .top(px(metrics.session_indicator_inset_y))
                            .bottom(px(metrics.session_indicator_inset_y))
                            .w(px(2.5))
                            .rounded_r(px(2.))
                            .bg(p.signal),
                    )
                })
                // Line 1: Primary 14px Session Title          5m [star][trash]
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_1p5()
                        .child(if is_renaming {
                            div()
                                .flex_1()
                                .min_w_0()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|_, _, _, cx| {
                                        cx.stop_propagation();
                                    }),
                                )
                                .on_key_down(cx.listener(
                                    |this, ev: &KeyDownEvent, window, cx| {
                                        if ev.keystroke.key.eq_ignore_ascii_case("escape") {
                                            window.prevent_default();
                                            cx.stop_propagation();
                                            this.cancel_session_rename(window, cx);
                                        }
                                    },
                                ))
                                .child(
                                    Input::new(&self.rename_input)
                                        .small()
                                        .appearance(true)
                                        .bordered(true),
                                )
                                .into_any_element()
                        } else if s.title == "Naming…" {
                            let (signal, ink, size) = (p.signal, p.ink_3, self.fs(14.));
                            let base = move || {
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .w(px(5.5))
                                            .h(px(5.5))
                                            .rounded_full()
                                            .bg(signal),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .text_size(size)
                                            .font_medium()
                                            .text_color(ink)
                                            .truncate()
                                            .child("Naming…"),
                                    )
                            };
                            let row = div().flex_1().min_w_0();
                            if motion.allow_ambient_pulse() {
                                row.child(scene_pulse(
                                    pulse_sine(1050, 0.0, 0.32, 1.0, 0.0),
                                    base(),
                                ))
                                .into_any_element()
                            } else {
                                row.child(base()).into_any_element()
                            }
                        } else {
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                // A child's line ends at its title; the word on the right has the color.
                                .when_some(light.filter(|_| !child), |d, color| {
                                    let dot = div().size(px(6.)).rounded_full().bg(color);
                                    d.child(div().flex_shrink_0().child(if is_live && !waits && motion.allow_ambient_pulse() {
                                        scene_pulse(pulse_sine(2400, 0.0, 0.3, 1.0, 0.0), dot)
                                    } else {
                                        dot.into_any_element()
                                    }))
                                })
                                .child(
                                    div()
                                        .min_w_0()
                                        .text_size(self.fs(if child { 13. } else { 14. }))
                                        .when(is_act, |d| d.font_semibold())
                                        .when(!is_act, |d| d.font_medium())
                                        .text_color(row_tones.title_color)
                                        .truncate()
                                        .child(s.title.clone()),
                                )
                                .when(fold_button, |d| {
                                    let fold_id = s.id.clone();
                                    let interactive = !self.has_modal_overlay_open();
                                    let focus = self.fold_focus(&s.id, cx);
                                    d.child(
                                        crate::ui::a11y::a11y_button(
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!("sess-fold-{}", s.id))))
                                                .when(interactive, |d| d.track_focus(&focus)),
                                            p.signal,
                                            format!(
                                                "{} the {} sessions under {}",
                                                if folded { "Show" } else { "Hide" },
                                                kids,
                                                s.title
                                            ),
                                            interactive,
                                        )
                                        .flex_shrink_0()
                                        .h(px(20.))
                                        .px(px(4.))
                                        .rounded(crate::ui::palette::corner(5.))
                                        .flex()
                                        .items_center()
                                        .gap(px(3.))
                                        .cursor_pointer()
                                        .hover(move |st| st.bg(hover_bg))
                                        // The row under it opens the session on mouse down.
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.toggle_children(&fold_id, cx);
                                        }))
                                        .child(
                                            svg()
                                                .path("icons/chevron-down.svg")
                                                .size(px(11.))
                                                .with_transformation(gpui_kit::Transformation::rotate(gpui_kit::radians(
                                                    (turn_t - 1.) * std::f32::consts::FRAC_PI_2,
                                                )))
                                                .text_color(kids_color),
                                        )
                                        .when_some(kids_dot, |d, dot| {
                                            d.child(div().size(px(6.)).rounded_full().bg(dot).opacity(1. - turn_t))
                                        })
                                        .when(turn_t < 1., |d| {
                                            d.child(
                                                div()
                                                    .text_size(self.fs(11.5))
                                                    .text_color(kids_color)
                                                    .opacity(1. - turn_t)
                                                    .child(kids.to_string()),
                                            )
                                        }),
                                    )
                                })
                                .into_any_element()
                        })
                        .when(is_renaming, |row| {
                            let interactive = !self.has_modal_overlay_open();
                            row.child(
                                div()
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(2.))
                                    .child(
                                        crate::ui::a11y::a11y_button(
                                            div().id(ElementId::Name(SharedString::from(
                                                format!("sess-rename-save-{}", s.id),
                                            ))),
                                            p.signal,
                                            "Save session name",
                                            interactive,
                                        )
                                            .w(px(20.))
                                            .h(px(20.))
                                            .flex_shrink_0()
                                            .rounded(crate::ui::palette::corner(5.))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .hover(move |st| st.bg(hover_bg))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _, window, cx| {
                                                    window.prevent_default();
                                                    cx.stop_propagation();
                                                    this.commit_session_rename(window, cx);
                                                }),
                                            )
                                            .child(
                                                svg()
                                                    .path("icons/check.svg")
                                                    .size(px(12.))
                                                    .text_color(selected_ink),
                                            ),
                                    )
                                    .child(
                                        crate::ui::a11y::a11y_button(
                                            div().id(ElementId::Name(SharedString::from(
                                                format!("sess-rename-cancel-{}", s.id),
                                            ))),
                                            p.signal,
                                            "Cancel rename",
                                            interactive,
                                        )
                                            .w(px(20.))
                                            .h(px(20.))
                                            .flex_shrink_0()
                                            .rounded(crate::ui::palette::corner(5.))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .hover(move |st| st.bg(hover_bg))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _, window, cx| {
                                                    window.prevent_default();
                                                    cx.stop_propagation();
                                                    this.cancel_session_rename(window, cx);
                                                }),
                                            )
                                            .child(
                                                svg()
                                                    .path("icons/close.svg")
                                                    .size(px(12.))
                                                    .text_color(p.ink_3),
                                            ),
                                    ),
                            )
                        })
                        .when(!is_renaming, |row| {
                            let ren_id = s.id.clone();
                            let arc_id = s.id.clone();
                            let del_id = s.id.clone();
                            let del_armed = self
                                .confirm_delete_session
                                .as_ref()
                                .is_some_and(|(k, t)| {
                                    *k == s.id && t.elapsed() < super::CONFIRM_MAX_AGE
                                });
                            // Row actions share one quiet tone. Hidden ones take no width
                            // at rest (GPUI applies group-hover styles at layout), so the
                            // title keeps the whole row until the pointer arrives.
                            const ACTION_REST: f32 = 0.55;
                            let reveal = |d: Stateful<Div>, w: f32, at_rest: bool| {
                                if at_rest {
                                    d.w(px(w)).ml(px(2.)).opacity(ACTION_REST)
                                } else {
                                    d.w(px(0.))
                                        .ml(px(0.))
                                        .overflow_hidden()
                                        .opacity(0.0)
                                        .group_hover(row_group.clone(), move |st| {
                                            st.w(px(w)).ml(px(2.)).opacity(ACTION_REST)
                                        })
                                }
                            };
                            let action_btn = |id: String| {
                                div()
                                    .id(ElementId::Name(SharedString::from(id)))
                                    .h(px(20.))
                                    .flex_shrink_0()
                                    .rounded(crate::ui::palette::corner(5.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                            };
                            let tip = |label: &'static str| {
                                move |window: &mut gpui_kit::Window, cx: &mut gpui_kit::App| {
                                    gpui_kit::component::tooltip::Tooltip::new(label)
                                        .build(window, cx)
                                }
                            };
                            row.child(
                                div()
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .child(
                                        div()
                                            .pr(px(2.))
                                            .text_size(self.fs(11.5))
                                            .text_color(light.unwrap_or(p.ink_3))
                                            .child(if needs_answer {
                                                "asking".to_string()
                                            } else if is_live {
                                                "live".to_string()
                                            } else if stopped {
                                                "stopped".to_string()
                                            } else if hide_age {
                                                String::new()
                                            } else {
                                                age
                                            }),
                                    )
                                    .child(
                                        reveal(action_btn(format!("sess-ren-{}", s.id)), 18., is_act)
                                            .hover(move |st| st.opacity(1.0).bg(hover_bg))
                                            .tooltip(tip("Rename"))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, _, window, cx| {
                                                    window.prevent_default();
                                                    cx.stop_propagation();
                                                    this.begin_session_rename(
                                                        &ren_id, window, cx,
                                                    );
                                                }),
                                            )
                                            .child(
                                                svg()
                                                    .path("icons/pencil.svg")
                                                    .size(px(12.))
                                                    .text_color(p.ink_2),
                                            ),
                                    )
                                    .child(
                                        reveal(
                                            action_btn(format!("sess-arc-{}", s.id)),
                                            18.,
                                            is_archived || is_act,
                                        )
                                            .when(is_archived, |d| d.opacity(0.9))
                                            .hover(move |st| st.opacity(1.0).bg(hover_bg))
                                            .tooltip(tip(if is_archived {
                                                "Unarchive"
                                            } else {
                                                "Archive"
                                            }))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, _, window, cx| {
                                                    window.prevent_default();
                                                    cx.stop_propagation();
                                                    this.toggle_session_archive(
                                                        &arc_id, cx,
                                                    );
                                                }),
                                            )
                                            .child(
                                                svg()
                                                    .path(if is_archived {
                                                        "icons/unarchive.svg"
                                                    } else {
                                                        "icons/archive.svg"
                                                    })
                                                    .size(px(12.))
                                                    .text_color(if is_archived {
                                                        selected_ink
                                                    } else {
                                                        p.ink_2
                                                    }),
                                            ),
                                    )
                                    .child({
                                        let pin = self.attach_fluid_control(
                                            div()
                                                .id(ElementId::Name(pin_key.clone()))
                                                .h(px(20.))
                                                .flex_shrink_0()
                                                .rounded(crate::ui::palette::corner(5.))
                                                .when(is_pinned && !is_act, |d| {
                                                    d.bg(p.signal_soft)
                                                })
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .when(!fluid, |d| {
                                                    d.hover(move |st| st.bg(hover_bg).opacity(1.0))
                                                        .active(|st| crate::ui::theme::press(st, 0.72))
                                                })
                                                .when(fluid, |d| d.hover(|st| st.opacity(1.0))),
                                            pin_key,
                                            pin_vis,
                                            cx,
                                        );
                                        // A pinned star always shows at full strength.
                                        (if is_pinned {
                                            pin.w(px(20.)).ml(px(2.))
                                        } else {
                                            reveal(pin, 20., is_act)
                                        })
                                            .tooltip(tip(if is_pinned { "Unpin" } else { "Pin" }))
                                            .on_mouse_down(MouseButton::Left, {
                                                let pin_id = s.id.clone();
                                                cx.listener(move |this, _, window, cx| {
                                                    window.prevent_default();
                                                    cx.stop_propagation();
                                                    this.toggle_session_pin(&pin_id, cx);
                                                })
                                            })
                                            .child(
                                                pin_vis.apply_to_svg(
                                                    svg()
                                                        .path(if is_pinned {
                                                            "icons/star-fill.svg"
                                                        } else {
                                                            "icons/star.svg"
                                                        })
                                                        .size(px(12.))
                                                        .text_color(pin_icon_color),
                                                ),
                                            )
                                    })
                                    .child({
                                        // Deleting a session cannot be undone: the first
                                        // click arms (red), a second click deletes.
                                        let del = action_btn(format!("sess-del-{}", s.id));
                                        (if del_armed {
                                            del.w(px(20.))
                                                .ml(px(2.))
                                                .bg(p.diff_del_bg)
                                                .tooltip(tip("Click again to delete"))
                                        } else {
                                            reveal(del, 20., is_act)
                                                .hover(move |st| {
                                                    st.opacity(1.0).bg(p.signal_soft)
                                                })
                                                .tooltip(tip("Delete session"))
                                        })
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    let mine = this.confirm_delete_session.take();
                                                    this.disarm_confirmations();
                                                    this.confirm_delete_session = mine;
                                                    if super::confirm_step(
                                                        &mut this.confirm_delete_session,
                                                        del_id.clone(),
                                                        Instant::now(),
                                                        super::CONFIRM_MIN_GAP,
                                                    ) {
                                                        this.delete_session_by_id(&del_id, cx);
                                                    } else {
                                                        MuApp::schedule_confirm_repaint(cx);
                                                    }
                                                    cx.notify();
                                                }),
                                            )
                                            .child(
                                                svg()
                                                    .path("icons/trash.svg")
                                                    .size(px(12.))
                                                    .text_color(if del_armed {
                                                        p.diff_del_fg
                                                    } else {
                                                        p.ink_2
                                                    }),
                                            )
                                    }),
                            )
                        }),
                )
                // Line 2: Quiet `project / branch` subtitle          [provider mark]
                // A child runs in its parent's folder, so its row is the title alone.
                .when(!child, |d| d.child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(self.fs(12.))
                                .text_color(row_tones.subtitle_color)
                                .truncate()
                                .child(subtitle),
                        )
                        .when(self.config.appearance.show_provider_logos, |row| {
                            row.child(
                                div()
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .opacity(row_tones.provider_icon_opacity)
                                    .children(
                                        providers
                                            .into_iter()
                                            .map(|pr| {
                                                self.render_provider_icon_with_vis(
                                                    pr, 11.5, row_vis,
                                                )
                                            }),
                                    ),
                            )
                        }),
                ));
        if child {
            // A line down from the parent with a tick to each title; it curves into the last
            // one. It stays left of the row, clear of the highlight. The gap above the row is
            // part of what folds, so the line runs through unbroken.
            let gap = px(metrics.session_item_gap);
            let line = || {
                div()
                    .absolute()
                    .left(px(2. - CHILD_INDENT_PX))
                    .w(px(CHILD_INDENT_PX - 5.))
                    .border_l_1()
                    .border_color(blend_over(Rgba { a: 0.75, ..p.ink_3 }, p.bg_1))
            };
            let tied = div()
                .relative()
                .w_full()
                .child(
                    line()
                        .top(-gap)
                        .bottom(relative(0.5))
                        .border_b_1()
                        .when(!joins_below, |l| l.rounded_bl(crate::ui::palette::corner(6.))),
                )
                .when(joins_below, |d| d.child(line().top(relative(0.5)).bottom_0()))
                .child(row);
            let inset = child_inset(&metrics);
            div().w_full().pt(inset.y).pl(inset.x).child(tied).into_any_element()
        } else {
            row.into_any_element()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AppearanceSettings, SurfaceTheme};
    use crate::model::AgentNode;
    use crate::ui::palette::ACCENT_PRESETS;
    use chrono::{Duration as ChronoDuration, TimeZone};

    fn make_session(
        title: &str,
        working_dir: &str,
        branch: &str,
        updated_at: DateTime<Local>,
        pinned: bool,
    ) -> Session {
        let mut s = Session::new_blank(
            working_dir.into(),
            branch.into(),
            AgentNode::default_chain(),
            1,
        );
        s.title = title.into();
        s.updated_at = updated_at;
        s.pinned = pinned;
        s
    }

    fn local_noon(year: i32, month: u32, day: u32) -> DateTime<Local> {
        let naive = NaiveDate::from_ymd_opt(year, month, day)
            .unwrap()
            .and_hms_opt(12, 0, 0)
            .unwrap();
        Local
            .from_local_datetime(&naive)
            .earliest()
            .expect("valid local datetime")
    }

    #[test]
    fn pinned_sessions_group_at_top_and_omit_from_date_groups() {
        let today_dt = local_noon(2026, 6, 15);
        let today = today_dt.date_naive();
        let yesterday_dt = local_noon(2026, 6, 14);
        let earlier_dt = local_noon(2026, 6, 10);

        let sessions = vec![
            make_session("Alpha", "/repo/a", "main", today_dt, false),
            make_session("Beta", "/repo/b", "feat", yesterday_dt, true),
            make_session("Gamma", "/repo/c", "fix", earlier_dt, true),
        ];

        let sections = visible_session_sections(&sessions, SessionFilter::All, "", today);
        assert_eq!(sections.len(), 2);
        assert_eq!(sections[0].heading, "Pinned");
        assert!(sections[0].is_pinned_group);
        assert_eq!(
            sections[0]
                .sessions
                .iter()
                .map(|(i, s)| (*i, s.title.as_str()))
                .collect::<Vec<_>>(),
            vec![(1, "Beta"), (2, "Gamma")]
        );

        assert_eq!(sections[1].heading, "Today");
        assert!(!sections[1].is_pinned_group);
        assert_eq!(
            sections[1]
                .sessions
                .iter()
                .map(|(i, s)| (*i, s.title.as_str()))
                .collect::<Vec<_>>(),
            vec![(0, "Alpha")]
        );
    }

    #[test]
    fn date_boundaries_group_today_yesterday_earlier_and_preserve_order() {
        // Test across a month boundary (July 1 -> June 30 -> June 29).
        let today_dt = local_noon(2026, 7, 1);
        let today = today_dt.date_naive();
        let yesterday_dt = local_noon(2026, 6, 30);
        let two_days_ago_dt = local_noon(2026, 6, 29);
        let future_dt = today_dt + ChronoDuration::hours(2);

        let sessions = vec![
            make_session("Today 1", "/repo/a", "main", today_dt, false),
            make_session("Earlier 1", "/repo/a", "main", two_days_ago_dt, false),
            make_session("Yesterday 1", "/repo/a", "main", yesterday_dt, false),
            make_session("Today 2", "/repo/a", "main", future_dt, false),
            make_session("Yesterday 2", "/repo/a", "main", yesterday_dt, false),
            make_session("Earlier 2", "/repo/a", "main", two_days_ago_dt, false),
        ];

        let sections = visible_session_sections(&sessions, SessionFilter::All, "", today);
        assert_eq!(
            sections.iter().map(|s| s.heading).collect::<Vec<_>>(),
            vec!["Today", "Yesterday", "Earlier"]
        );
        assert_eq!(
            sections[0]
                .sessions
                .iter()
                .map(|(_, s)| s.title.as_str())
                .collect::<Vec<_>>(),
            vec!["Today 1", "Today 2"]
        );
        assert_eq!(
            sections[1]
                .sessions
                .iter()
                .map(|(_, s)| s.title.as_str())
                .collect::<Vec<_>>(),
            vec!["Yesterday 1", "Yesterday 2"]
        );
        assert_eq!(
            sections[2]
                .sessions
                .iter()
                .map(|(_, s)| s.title.as_str())
                .collect::<Vec<_>>(),
            vec!["Earlier 1", "Earlier 2"]
        );
    }

    #[test]
    fn children_are_listed_under_their_parent() {
        let (now, old) = (local_noon(2026, 6, 15), local_noon(2026, 6, 10));
        let mk = |t: &str, at, pinned, parent: Option<&str>| {
            let mut s = make_session(t, "/repo/a", "main", at, pinned);
            s.id = t.into();
            s.parent_id = parent.map(Into::into);
            s
        };
        let list = |sessions: &[Session], active: usize, unfold: bool| -> Vec<(&'static str, Vec<String>)> {
            let sections = visible_session_sections(sessions, SessionFilter::All, "", now.date_naive());
            nest_sections(sections, active, unfold)
                .into_iter()
                .map(|(h, _, rows)| (h, rows.iter().filter(|r| !r.folded_away).map(|r| format!("{}{}", if r.child { "-" } else { "" }, r.session.title)).collect()))
                .collect()
        };
        // A child that worked today brings its older parent up with it; the parent's own place goes.
        let mut s = vec![
            mk("other", now, false, None),
            mk("kid1", now, false, Some("root")),
            mk("alone", now, false, Some("gone")),
            mk("root", old, false, None),
            mk("kid2", old, false, Some("root")),
        ];
        let v = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(list(&s, 0, false), vec![("Today", v(&["other", "root", "-kid1", "-kid2", "alone"]))]);
        // Folded: only the open child stays, and a search shows them all.
        s[3].children_folded = true;
        assert_eq!(list(&s, 0, false), vec![("Today", v(&["other", "root", "alone"]))]);
        assert_eq!(list(&s, 4, false), vec![("Today", v(&["other", "root", "-kid2", "alone"]))]);
        assert_eq!(list(&s, 0, true)[0].1.len(), 5);
        let joins = |s: &[Session], active: usize| -> Vec<bool> {
            let sections = visible_session_sections(s, SessionFilter::All, "", now.date_naive());
            let rows = nest_sections(sections, active, false).remove(0).2;
            rows.iter().filter(|r| r.child && !r.folded_away).map(|r| r.joins_below).collect()
        };
        assert_eq!(joins(&s, 4), [false], "alone while its sibling is folded away");
        s[3].children_folded = false;
        assert_eq!(joins(&s, 0), [true, false]);
        // A child pinned on its own leaves the family; a pinned parent takes its children along.
        s[3].children_folded = false;
        s[1].pinned = true;
        assert_eq!(list(&s, 0, false), vec![("Pinned", v(&["kid1"])), ("Today", v(&["other", "alone"])), ("Earlier", v(&["root", "-kid2"]))]);
        s[3].pinned = true;
        assert_eq!(list(&s, 0, false), vec![("Pinned", v(&["root", "-kid1", "-kid2"])), ("Today", v(&["other", "alone"]))]);
    }

    #[test]
    fn a_finished_session_stays_marked_until_the_user_moves_on() {
        let mut f = Finished::default();
        f.update("a", [("a", true, false), ("b", true, false), ("old", false, true)].into_iter());
        assert!(!f.has("a") && !f.has("old"), "only what finished since mu started");
        f.update("a", [("a", false, true), ("b", false, true)].into_iter());
        assert!(f.has("a") && f.has("b"));
        f.update("b", [("a", false, true), ("b", false, true)].into_iter());
        assert!(!f.has("a") && f.has("b"), "left / still open");
        f.update("b", [("b", true, false)].into_iter());
        assert!(!f.has("b"), "works again");
        f.update("b", [("b", false, false)].into_iter());
        assert!(!f.has("b"), "stopped by the user");
    }

    #[test]
    fn running_sessions_stand_above_everything() {
        let today = NaiveDate::from_ymd_opt(2026, 9, 14).unwrap();
        let at = |day| Local.with_ymd_and_hms(2026, 9, day, 10, 0, 0).unwrap();
        let mk = |t: &str, day, pinned| make_session(t, "/repo/a", "main", at(day), pinned);
        let sessions = [mk("new", 14, false), mk("pin", 14, true), mk("old, at work", 2, false), mk("pin, at work", 14, true)];
        let mut sections = visible_session_sections(&sessions, SessionFilter::All, "", today);
        running_first(&mut sections, |s| s.title.ends_with("at work"));
        let got: Vec<_> = sections.iter().map(|s| (s.heading, s.sessions.iter().map(|r| r.0).collect::<Vec<_>>())).collect();
        assert_eq!(got, [("Running", vec![2, 3]), ("Pinned", vec![1]), ("Today", vec![0])]);
        let mut sections = visible_session_sections(&sessions, SessionFilter::All, "", today);
        running_first(&mut sections, |_| false);
        assert_eq!(sections[0].heading, "Pinned");
    }

    #[test]
    fn pinned_filter_and_empty_states() {
        let today_dt = local_noon(2026, 6, 15);
        let today = today_dt.date_naive();
        let sessions = vec![
            make_session("Unpinned A", "/repo/a", "main", today_dt, false),
            make_session("Unpinned B", "/repo/b", "dev", today_dt, false),
        ];

        let pinned_only = visible_session_sections(&sessions, SessionFilter::Pinned, "", today);
        assert!(pinned_only.is_empty());

        let mut with_pin = sessions;
        with_pin[1].pinned = true;
        let pinned_only = visible_session_sections(&with_pin, SessionFilter::Pinned, "", today);
        assert_eq!(pinned_only.len(), 1);
        assert_eq!(pinned_only[0].heading, "Pinned");
        assert_eq!(pinned_only[0].sessions.len(), 1);
        assert_eq!(pinned_only[0].sessions[0].1.title, "Unpinned B");
    }

    #[test]
    fn search_filters_within_groups_and_hides_empty_groups() {
        let today_dt = local_noon(2026, 6, 15);
        let today = today_dt.date_naive();
        let yesterday_dt = local_noon(2026, 6, 14);
        let earlier_dt = local_noon(2026, 6, 10);

        let sessions = vec![
            make_session("Webhook retry", "/work/api", "feat/retry", today_dt, true),
            make_session("Theme tokens", "/work/ui", "main", today_dt, false),
            make_session("Retry backoff", "/work/api", "fix/backoff", yesterday_dt, false),
            make_session("Legacy cleanup", "/work/old", "chore/old", earlier_dt, false),
        ];

        // Search matches one pinned + one yesterday -> Today & Earlier hidden.
        let sections = visible_session_sections(&sessions, SessionFilter::All, "  RETRY ", today);
        assert_eq!(
            sections.iter().map(|s| s.heading).collect::<Vec<_>>(),
            vec!["Pinned", "Yesterday"]
        );
        assert_eq!(sections[0].sessions[0].1.title, "Webhook retry");
        assert_eq!(sections[1].sessions[0].1.title, "Retry backoff");

        // Search + Pinned filter -> only matching pinned session.
        let pinned_search =
            visible_session_sections(&sessions, SessionFilter::Pinned, "backoff", today);
        assert!(pinned_search.is_empty());

        let pinned_match =
            visible_session_sections(&sessions, SessionFilter::Pinned, "api", today);
        assert_eq!(pinned_match.len(), 1);
        assert_eq!(pinned_match[0].sessions[0].1.title, "Webhook retry");
    }

    #[test]
    fn bump_active_session_to_top_preserves_pinned_group_and_order() {
        let today_dt = local_noon(2026, 6, 15);
        let today = today_dt.date_naive();
        let earlier_dt = local_noon(2026, 6, 10);

        let mut sessions = vec![
            make_session("Pinned 1", "/repo/a", "main", today_dt, true),
            make_session("Unpinned Today", "/repo/b", "main", today_dt, false),
            make_session("Pinned 2", "/repo/c", "main", earlier_dt, true),
        ];

        // Simulate bump_active_session_to_top on index 2 (Pinned 2):
        sessions[2].updated_at = today_dt;
        let bumped = sessions.remove(2);
        sessions.insert(0, bumped);

        let sections = visible_session_sections(&sessions, SessionFilter::All, "", today);
        assert_eq!(
            sections.iter().map(|s| s.heading).collect::<Vec<_>>(),
            vec!["Pinned", "Today"]
        );
        assert_eq!(
            sections[0]
                .sessions
                .iter()
                .map(|(_, s)| s.title.as_str())
                .collect::<Vec<_>>(),
            vec!["Pinned 2", "Pinned 1"]
        );
        assert_eq!(
            sections[1]
                .sessions
                .iter()
                .map(|(_, s)| s.title.as_str())
                .collect::<Vec<_>>(),
            vec!["Unpinned Today"]
        );

        // Now simulate bumping unpinned session (currently at index 2) to index 0:
        sessions[2].updated_at = today_dt;
        let bumped_unpinned = sessions.remove(2);
        sessions.insert(0, bumped_unpinned);

        let sections = visible_session_sections(&sessions, SessionFilter::All, "", today);
        assert_eq!(
            sections.iter().map(|s| s.heading).collect::<Vec<_>>(),
            vec!["Pinned", "Today"]
        );
        assert_eq!(sections[0].sessions.len(), 2);
        assert_eq!(sections[1].sessions[0].1.title, "Unpinned Today");
    }

    #[test]
    fn star_and_filter_ink_meets_aa_contrast_on_all_four_surfaces() {
        for theme in SurfaceTheme::all() {
            for (name, hex) in ACCENT_PRESETS {
                let app = AppearanceSettings {
                    theme,
                    accent_hex: hex.into(),
                    ..AppearanceSettings::default()
                };
                let p = OledPalette::from_appearance(&app);
                let ink = accent_label_ink(&p);
                let tinted_0 = blend_over(p.signal_soft, p.bg_0);
                let tinted_2 = blend_over(p.signal_soft, p.bg_2);
                assert!(
                    wcag_contrast(ink, tinted_0) >= 4.5,
                    "low pinned star contrast on bg_0+tint for {theme:?} / {name}"
                );
                assert!(
                    wcag_contrast(ink, tinted_2) >= 4.5,
                    "low pinned star contrast on bg_2+tint for {theme:?} / {name}"
                );
                assert!(
                    wcag_contrast(p.ink_3, p.bg_0) >= 4.5,
                    "low unpinned star contrast on bg_0 for {theme:?} / {name}"
                );
                assert!(
                    wcag_contrast(p.ink_2, p.bg_2) >= 4.5,
                    "low active unpinned star contrast on bg_2 for {theme:?} / {name}"
                );
            }
        }
    }

    #[test]
    fn resolve_session_index_by_id_tracks_reorders_and_returns_none_when_deleted() {
        let today_dt = local_noon(2026, 6, 15);
        let mut sessions = vec![
            make_session("First", "/repo/a", "main", today_dt, false),
            make_session("Second", "/repo/b", "main", today_dt, false),
            make_session("Third", "/repo/c", "main", today_dt, false),
        ];
        let first_id = sessions[0].id.clone();
        let second_id = sessions[1].id.clone();
        let third_id = sessions[2].id.clone();

        assert_eq!(resolve_session_index_by_id(&sessions, &second_id), Some(1));

        // Simulate a remote prompt bumping "Third" to index 0 between render and click.
        let bumped = sessions.remove(2);
        sessions.insert(0, bumped);

        // Stale index 1 now points to "First", while resolving by id still finds "Second" at 2.
        assert_eq!(sessions[1].id, first_id);
        assert_eq!(resolve_session_index_by_id(&sessions, &second_id), Some(2));
        assert_eq!(resolve_session_index_by_id(&sessions, &third_id), Some(0));

        // Deleting "Second" leaves no stale fallback: looking up its id returns None.
        let remove_idx = resolve_session_index_by_id(&sessions, &second_id).unwrap();
        sessions.remove(remove_idx);
        assert_eq!(resolve_session_index_by_id(&sessions, &second_id), None);
        assert_eq!(sessions.len(), 2);
        assert_eq!(sessions[0].id, third_id);
        assert_eq!(sessions[1].id, first_id);
    }

    #[test]
    fn session_emphasis_tracks_blend_active_tones_in_fluid_and_snap_non_fluid() {
        let t0 = Instant::now();
        let fluid = MotionSpec::new(AnimationFeel::Fluid, false);
        let p = OledPalette::from_appearance(&AppearanceSettings::default());
        let selected_ink = accent_label_ink(&p);

        let mut tracks = SessionEmphasisTracks::new();
        // Initial sync seeds settled without animating.
        assert_eq!(tracks.sample_or_sync("s1", true, t0, fluid), 1.0);
        assert_eq!(tracks.sample_or_sync("s2", false, t0, fluid), 0.0);
        assert!(!tracks.is_animating(t0, fluid));

        // Switch active from s1 -> s2: both tracks animate over 200ms.
        assert_eq!(tracks.sample_or_sync("s1", false, t0, fluid), 1.0);
        assert_eq!(tracks.sample_or_sync("s2", true, t0, fluid), 0.0);
        assert!(tracks.is_animating(t0, fluid));

        let t_mid = t0 + Duration::from_millis(80);
        let s1_mid = tracks.sample_or_sync("s1", false, t_mid, fluid);
        let s2_mid = tracks.sample_or_sync("s2", true, t_mid, fluid);
        assert!(s1_mid > 0.0 && s1_mid < 1.0);
        assert!(s2_mid > 0.0 && s2_mid < 1.0);

        let mid_tones = compute_session_active_tones(
            &p,
            selected_ink,
            s2_mid,
            0.0,
            true,
            false,
            false,
            true,
        );
        assert_ne!(mid_tones.title_color, p.ink_2);
        assert_ne!(mid_tones.title_color, p.ink_1);
        assert_ne!(mid_tones.pin_icon_color, p.ink_3);
        assert_ne!(mid_tones.pin_icon_color, p.ink_2);
        assert!(mid_tones.provider_icon_opacity > 0.65 && mid_tones.provider_icon_opacity < 0.95);

        let t_done = t0 + Duration::from_millis(200);
        assert_eq!(tracks.sample_or_sync("s1", false, t_done, fluid), 0.0);
        assert_eq!(tracks.sample_or_sync("s2", true, t_done, fluid), 1.0);
        assert!(!tracks.is_animating(t_done, fluid));

        // Hover preservation when inactive in Fluid.
        let hover_tones = compute_session_active_tones(
            &p,
            selected_ink,
            0.0,
            1.0,
            false,
            false,
            false,
            true,
        );
        assert_eq!(hover_tones.title_color, lerp_rgba(p.ink_2, p.ink_1, 0.55));

        // Non-Fluid and reduced motion snap immediately and preserve exact static tones.
        for spec in [
            MotionSpec::new(AnimationFeel::Instant, false),
            MotionSpec::new(AnimationFeel::Fluid, true),
        ] {
            let mut static_tracks = SessionEmphasisTracks::new();
            assert_eq!(static_tracks.sample_or_sync("s1", false, t0, spec), 0.0);
            assert_eq!(static_tracks.sample_or_sync("s1", true, t0, spec), 1.0);
            assert!(!static_tracks.is_animating(t0, spec));
        }

        let static_act = compute_session_active_tones(
            &p,
            selected_ink,
            0.3,
            0.8,
            true,
            false,
            false,
            false,
        );
        assert_eq!(static_act.title_color, p.ink_1);
        assert_eq!(static_act.subtitle_color, p.ink_3);
        assert_eq!(static_act.pin_icon_color, p.ink_2);
        assert!((static_act.provider_icon_opacity - 0.95).abs() < 1e-5);

        let static_inact = compute_session_active_tones(
            &p,
            selected_ink,
            0.7,
            0.8,
            false,
            false,
            false,
            false,
        );
        assert_eq!(static_inact.title_color, p.ink_2);
        assert_eq!(static_inact.subtitle_color, p.ink_3);
        assert_eq!(static_inact.pin_icon_color, p.ink_3);
        assert!((static_inact.provider_icon_opacity - 0.65).abs() < 1e-5);
    }
}
