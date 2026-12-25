use gpui_kit::{
    AnyElement, Context, Div, ElementId, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled, Window,
    component::{StyledExt as _, scroll::ScrollableElement as _},
    div, prelude::FluentBuilder as _, px, svg,
};

use crate::PlaygroundApp;
use crate::accent_label_ink;
use crate::config::UiDensity;
use crate::layout::{
    DIVIDER_WIDTH_PX, DividerSide, EffectiveLayoutWidths, LayoutDensityMetrics, SAMPLE_SESSIONS,
    SessionFilter, WIDTH_STEP_PX,
};
use crate::ui::assets::provider_svg_path;
use crate::ui::palette::OledPalette;
use crate::ui::primitives::{BadgeTone, chrome_pill, kbd_chip, status_badge};

impl PlaygroundApp {
    pub(crate) fn render_layout_stage(
        &self,
        p: &OledPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let viewport_w: f32 = window.viewport_size().width.into();
        let layout = &self.state.layout;
        let metrics = layout.density_metrics();
        let eff = layout.effective_widths(viewport_w);
        let is_dragging = layout.active_drag.is_some();

        let toolbar = self.render_layout_toolbar(p, &metrics, &eff, viewport_w, cx);

        let left_pane = if layout.left_visible && eff.left_px > 0.0 {
            Some(self.render_layout_sessions_pane(p, &metrics, &eff, viewport_w, cx))
        } else {
            None
        };

        let left_divider = if layout.left_visible && eff.left_px > 0.0 {
            Some(self.render_layout_divider(
                p,
                DividerSide::Left,
                layout.active_drag.is_some_and(|d| d.side == DividerSide::Left),
                cx,
            ))
        } else {
            None
        };

        let right_divider = if layout.right_visible && eff.right_px > 0.0 {
            Some(self.render_layout_divider(
                p,
                DividerSide::Right,
                layout.active_drag.is_some_and(|d| d.side == DividerSide::Right),
                cx,
            ))
        } else {
            None
        };

        let right_pane = if layout.right_visible && eff.right_px > 0.0 {
            Some(self.render_layout_inspector_pane(p, &metrics, &eff, viewport_w, cx))
        } else {
            None
        };

        let center_pane = div()
            .id("layout-center-pane")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .bg(p.bg_0)
            .flex()
            .flex_col()
            .child(self.render_composer_stage_with_density(p, Some(metrics), window, cx));

        div()
            .id("layout-studio-root")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .bg(p.bg_0)
            .when(is_dragging, |d| d.cursor_col_resize())
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                if this.state.layout.active_drag.is_none() {
                    return;
                }
                if ev.pressed_button != Some(MouseButton::Left) {
                    if this.state.layout.end_drag() {
                        cx.notify();
                    }
                    return;
                }
                let current_x: f32 = ev.position.x.into();
                let vw: f32 = window.viewport_size().width.into();
                if this.state.layout.update_drag(current_x, vw) {
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    if this.state.layout.end_drag() {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    if this.state.layout.end_drag() {
                        cx.notify();
                    }
                }),
            )
            .child(toolbar)
            .child(
                div()
                    .id("layout-panes-row")
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_row()
                    .overflow_hidden()
                    .children(left_pane)
                    .children(left_divider)
                    .child(center_pane)
                    .children(right_divider)
                    .children(right_pane),
            )
            .into_any_element()
    }

    fn render_layout_toolbar(
        &self,
        p: &OledPalette,
        metrics: &LayoutDensityMetrics,
        eff: &EffectiveLayoutWidths,
        viewport_w: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let layout = &self.state.layout;
        let selected_ink = accent_label_ink(p);
        let rad = px(6.);
        let show_shortcut_chips = viewport_w >= 920.0;

        let width_summary = if layout.focus_mode {
            format!("Focus · {} px", eff.center_px.round() as i32)
        } else {
            let l = eff.left_px.round() as i32;
            let c = eff.center_px.round() as i32;
            let r = eff.right_px.round() as i32;
            if eff.clamped {
                format!("{l} · {c} · {r} px (clamped)")
            } else {
                format!("{l} · {c} · {r} px")
            }
        };

        div()
            .id("layout-toolbar")
            .w_full()
            .px(px(metrics.toolbar_px))
            .py(px(metrics.toolbar_py))
            .bg(p.bg_0)
            .border_b_1()
            .border_color(p.line)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(metrics.toolbar_gap))
            .flex_wrap()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(metrics.toolbar_gap))
                    .flex_wrap()
                    .child(
                        chrome_pill("layout-toggle-sessions", p, layout.left_visible, rad)
                            .h(px(25.))
                            .px(px(7.))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    window.prevent_default();
                                    this.toggle_layout_sessions(cx);
                                }),
                            )
                            .child(
                                svg()
                                    .path("icons/sidebar.svg")
                                    .size(px(12.5))
                                    .text_color(if layout.left_visible {
                                        selected_ink
                                    } else {
                                        p.ink_3
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .when(layout.left_visible, |d| d.font_medium())
                                    .text_color(if layout.left_visible {
                                        selected_ink
                                    } else {
                                        p.ink_2
                                    })
                                    .child("Sessions"),
                            )
                            .when(show_shortcut_chips, |d| d.child(kbd_chip(p, "Ctrl+B"))),
                    )
                    .child(
                        chrome_pill("layout-toggle-inspector", p, layout.right_visible, rad)
                            .h(px(25.))
                            .px(px(7.))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    window.prevent_default();
                                    this.toggle_layout_inspector(cx);
                                }),
                            )
                            .child(
                                svg()
                                    .path("icons/files.svg")
                                    .size(px(12.5))
                                    .text_color(if layout.right_visible {
                                        selected_ink
                                    } else {
                                        p.ink_3
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .when(layout.right_visible, |d| d.font_medium())
                                    .text_color(if layout.right_visible {
                                        selected_ink
                                    } else {
                                        p.ink_2
                                    })
                                    .child("Inspector"),
                            )
                            .when(show_shortcut_chips, |d| d.child(kbd_chip(p, "Ctrl+I"))),
                    )
                    .child(div().w(px(1.)).h(px(14.)).bg(p.line))
                    .child(
                        div()
                            .id("layout-density-group")
                            .p(px(2.))
                            .rounded(px(7.))
                            .bg(p.bg_1)
                            .border_1()
                            .border_color(p.line)
                            .flex()
                            .items_center()
                            .gap(px(2.))
                            .children(UiDensity::all().into_iter().map(|density| {
                                let active = layout.density == density;
                                let hover_bg = p.hover;
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "layout-density-{}",
                                        density.label().to_lowercase()
                                    ))))
                                    .h(px(21.))
                                    .px(px(7.))
                                    .rounded(px(5.))
                                    .bg(if active { p.signal_soft } else { p.bg_1 })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(hover_bg))
                                    .active(|s| s.opacity(0.78))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, window, cx| {
                                            window.prevent_default();
                                            this.set_layout_density(density, cx);
                                        }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .when(active, |d| d.font_medium())
                                            .text_color(if active { selected_ink } else { p.ink_2 })
                                            .child(density.label()),
                                    )
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(metrics.toolbar_gap))
                    .flex_wrap()
                    .child(
                        div()
                            .id("layout-width-readout")
                            .px(px(7.))
                            .py(px(2.5))
                            .rounded(px(5.))
                            .bg(p.bg_1)
                            .border_1()
                            .border_color(p.line)
                            .text_size(px(11.))
                            .text_color(p.ink_2)
                            .child(width_summary),
                    )
                    .child(
                        chrome_pill("layout-toggle-focus", p, layout.focus_mode, rad)
                            .h(px(25.))
                            .px(px(8.))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    window.prevent_default();
                                    this.toggle_layout_focus(cx);
                                }),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .when(layout.focus_mode, |d| d.font_medium())
                                    .text_color(if layout.focus_mode {
                                        selected_ink
                                    } else {
                                        p.ink_2
                                    })
                                    .child(if layout.focus_mode {
                                        "Exit focus"
                                    } else {
                                        "Focus"
                                    }),
                            )
                            .when(layout.focus_mode, |d| d.child(kbd_chip(p, "Esc"))),
                    )
                    .child(
                        chrome_pill("layout-restore-btn", p, false, rad)
                            .h(px(25.))
                            .px(px(7.))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    window.prevent_default();
                                    this.restore_layout_defaults(cx);
                                }),
                            )
                            .child(
                                svg()
                                    .path("icons/revert.svg")
                                    .size(px(12.))
                                    .text_color(p.ink_3),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(p.ink_2)
                                    .child("Restore layout"),
                            ),
                    ),
            )
    }

    fn render_layout_divider(
        &self,
        p: &OledPalette,
        side: DividerSide,
        active: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let hover_line = p.signal;
        let base_line = if active { p.signal } else { p.line };
        let id = match side {
            DividerSide::Left => "layout-divider-left",
            DividerSide::Right => "layout-divider-right",
        };

        div()
            .id(id)
            .w(px(DIVIDER_WIDTH_PX))
            .h_full()
            .flex_shrink_0()
            .bg(p.bg_0)
            .flex()
            .items_center()
            .justify_center()
            .cursor_col_resize()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    let start_x: f32 = ev.position.x.into();
                    let vw: f32 = window.viewport_size().width.into();
                    this.state.layout.begin_drag(side, start_x, vw);
                    cx.notify();
                }),
            )
            .child(
                div()
                    .w(px(if active { 2.0 } else { 1.0 }))
                    .h_full()
                    .bg(base_line)
                    .hover(move |s| s.w(px(2.0)).bg(hover_line)),
            )
    }

    fn render_pane_width_stepper(
        &self,
        p: &OledPalette,
        side: DividerSide,
        effective_px: f32,
        viewport_w: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let hover_bg = p.hover;
        let prefix = match side {
            DividerSide::Left => "layout-left",
            DividerSide::Right => "layout-right",
        };
        let label = format!("{}px", effective_px.round() as i32);

        div()
            .flex()
            .items_center()
            .gap(px(3.))
            .flex_shrink_0()
            .child(
                div()
                    .id(ElementId::Name(SharedString::from(format!("{prefix}-dec"))))
                    .w(px(20.))
                    .h(px(20.))
                    .rounded(px(4.))
                    .bg(p.bg_1)
                    .border_1()
                    .border_color(p.line)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover_bg))
                    .active(|s| s.opacity(0.75))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            window.prevent_default();
                            this.step_layout_pane(side, -WIDTH_STEP_PX, viewport_w, cx);
                        }),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_medium()
                            .text_color(p.ink_2)
                            .child("-"),
                    ),
            )
            .child(
                div()
                    .min_w(px(36.))
                    .text_center()
                    .text_size(px(11.))
                    .text_color(p.ink_3)
                    .child(label),
            )
            .child(
                div()
                    .id(ElementId::Name(SharedString::from(format!("{prefix}-inc"))))
                    .w(px(20.))
                    .h(px(20.))
                    .rounded(px(4.))
                    .bg(p.bg_1)
                    .border_1()
                    .border_color(p.line)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover_bg))
                    .active(|s| s.opacity(0.75))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            window.prevent_default();
                            this.step_layout_pane(side, WIDTH_STEP_PX, viewport_w, cx);
                        }),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_medium()
                            .text_color(p.ink_2)
                            .child("+"),
                    ),
            )
    }

    fn toggle_layout_session_pin(&mut self, id: &'static str, cx: &mut Context<Self>) {
        if let Some(pinned) = self.state.layout.toggle_pin_session(id) {
            if let Some(session) = SAMPLE_SESSIONS.iter().find(|s| s.id == id) {
                self.state.last_feedback = if pinned {
                    format!("Pinned session: {}.", session.title)
                } else {
                    format!("Unpinned session: {}.", session.title)
                };
            }
            cx.notify();
        }
    }

    fn set_layout_session_filter(&mut self, filter: SessionFilter, cx: &mut Context<Self>) {
        if self.state.layout.set_session_filter(filter) {
            self.state.last_feedback = match filter {
                SessionFilter::All => "Showing all sample sessions.".into(),
                SessionFilter::Pinned => {
                    let count = self.state.layout.pinned_count();
                    format!("Showing pinned sessions ({count}).")
                }
            };
            cx.notify();
        }
    }

    fn render_layout_sessions_pane(
        &self,
        p: &OledPalette,
        metrics: &LayoutDensityMetrics,
        eff: &EffectiveLayoutWidths,
        viewport_w: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let selected_id = self.state.layout.selected_session_id;
        let active_filter = self.state.layout.session_filter;
        let pinned_count = self.state.layout.pinned_count();
        let sections = self.state.layout.visible_session_sections();
        let selected_ink = accent_label_ink(p);
        let hover_bg = p.hover;

        let filter_bar = div()
            .id("layout-sessions-filter-bar")
            .w_full()
            .px(px(metrics.pane_px))
            .py(px(6.))
            .border_b_1()
            .border_color(p.line)
            .child(
                div()
                    .w_full()
                    .p(px(2.))
                    .rounded(px(6.))
                    .bg(p.bg_1)
                    .border_1()
                    .border_color(p.line)
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .children(SessionFilter::all().into_iter().map(|filter| {
                        let active = active_filter == filter;
                        let id = match filter {
                            SessionFilter::All => "layout-sessions-filter-all",
                            SessionFilter::Pinned => "layout-sessions-filter-pinned",
                        };
                        let label = match filter {
                            SessionFilter::All => filter.label().to_string(),
                            SessionFilter::Pinned if pinned_count > 0 => {
                                format!("Pinned · {pinned_count}")
                            }
                            SessionFilter::Pinned => filter.label().to_string(),
                        };
                        div()
                            .id(id)
                            .flex_1()
                            .min_w_0()
                            .h(px(21.))
                            .px(px(6.))
                            .rounded(px(4.))
                            .bg(if active { p.signal_soft } else { p.bg_1 })
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .when(!active, |d| d.hover(move |s| s.bg(hover_bg)))
                            .active(|s| s.opacity(0.78))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, window, cx| {
                                    window.prevent_default();
                                    this.set_layout_session_filter(filter, cx);
                                }),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(11.))
                                    .when(active, |d| d.font_medium())
                                    .text_color(if active { selected_ink } else { p.ink_2 })
                                    .child(label),
                            )
                    })),
            );

        let mut list = div()
            .w_full()
            .px(px(metrics.pane_px))
            .py(px(metrics.pane_py))
            .flex()
            .flex_col()
            .gap(px(metrics.session_group_gap));

        if sections.is_empty() {
            list = list.child(
                div()
                    .id("layout-sessions-pinned-empty")
                    .w_full()
                    .rounded(px(8.))
                    .bg(p.bg_1)
                    .border_1()
                    .border_color(p.line)
                    .px(px(10.))
                    .py(px(12.))
                    .flex()
                    .flex_col()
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
                            .text_size(px(12.))
                            .font_medium()
                            .text_color(p.ink_1)
                            .child("No pinned sessions"),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(p.ink_3)
                            .child("Pin any session from the list to keep it at the top."),
                    )
                    .child(
                        div()
                            .id("layout-sessions-show-all-btn")
                            .mt(px(2.))
                            .px(px(8.))
                            .py(px(4.))
                            .rounded(px(5.))
                            .bg(p.bg_2)
                            .border_1()
                            .border_color(p.line_strong)
                            .text_size(px(11.5))
                            .font_medium()
                            .text_color(p.ink_1)
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover_bg))
                            .active(|s| s.opacity(0.76))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    window.prevent_default();
                                    this.set_layout_session_filter(SessionFilter::All, cx);
                                }),
                            )
                            .child("Show all"),
                    ),
            );
        } else {
            for section in sections {
                let heading = if section.is_pinned_group {
                    div()
                        .px(px(metrics.session_row_px))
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
                                        .text_color(selected_ink),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(11.))
                                        .font_semibold()
                                        .text_color(p.ink_2)
                                        .child(section.heading),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(10.5))
                                .text_color(p.ink_3)
                                .child(format!("{}", section.sessions.len())),
                        )
                } else {
                    div()
                        .px(px(metrics.session_row_px))
                        .pb(px(2.))
                        .text_size(px(11.))
                        .font_semibold()
                        .text_color(p.ink_3)
                        .child(section.heading)
                };

                let mut group_col = div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(metrics.session_item_gap))
                    .child(heading);

                for session in section.sessions {
                    let is_selected = session.id == selected_id;
                    let is_pinned = self.state.layout.is_session_pinned(session.id);
                    let sid = session.id;
                    let pin_icon_color = if is_pinned {
                        selected_ink
                    } else if is_selected {
                        p.ink_2
                    } else {
                        p.ink_3
                    };

                    group_col = group_col.child(
                        div()
                            .id(ElementId::Name(SharedString::from(format!(
                                "layout-session-{sid}"
                            ))))
                            .w_full()
                            .px(px(metrics.session_row_px))
                            .py(px(metrics.session_row_py))
                            .rounded(px(7.))
                            .bg(if is_selected { p.signal_soft } else { p.bg_0 })
                            .border_1()
                            .border_color(if is_selected { p.signal } else { p.bg_0 })
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .cursor_pointer()
                            .when(!is_selected, |d| d.hover(move |s| s.bg(hover_bg)))
                            .active(|s| s.opacity(0.8))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, window, cx| {
                                    window.prevent_default();
                                    this.select_layout_session(sid, cx);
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
                                            .flex_1()
                                            .truncate()
                                            .text_size(px(12.))
                                            .when(is_selected, |d| d.font_medium())
                                            .text_color(if is_selected {
                                                selected_ink
                                            } else {
                                                p.ink_1
                                            })
                                            .child(session.title),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_size(px(11.))
                                            .text_color(if is_selected {
                                                selected_ink
                                            } else {
                                                p.ink_3
                                            })
                                            .child(session.time_label),
                                    ),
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
                                            .flex_1()
                                            .truncate()
                                            .text_size(px(11.))
                                            .text_color(if is_selected { p.ink_2 } else { p.ink_3 })
                                            .child(session.branch),
                                    )
                                    .child(
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "layout-session-pin-{sid}"
                                            ))))
                                            .w(px(20.))
                                            .h(px(20.))
                                            .flex_shrink_0()
                                            .rounded(px(4.))
                                            .when(is_pinned && !is_selected, |d| {
                                                d.bg(p.signal_soft)
                                            })
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .hover(move |s| s.bg(hover_bg))
                                            .active(|s| s.opacity(0.72))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, _, window, cx| {
                                                    window.prevent_default();
                                                    cx.stop_propagation();
                                                    this.toggle_layout_session_pin(sid, cx);
                                                }),
                                            )
                                            .child(
                                                svg()
                                                    .path(if is_pinned {
                                                        "icons/star-fill.svg"
                                                    } else {
                                                        "icons/star.svg"
                                                    })
                                                    .size(px(11.5))
                                                    .text_color(pin_icon_color),
                                            ),
                                    ),
                            ),
                    );
                }

                list = list.child(group_col);
            }
        }

        let footer_label = if pinned_count > 0 {
            format!("{pinned_count} pinned · local only")
        } else {
            "Sample sessions · local only".to_string()
        };

        div()
            .id("layout-sessions-pane")
            .w(px(eff.left_px))
            .flex_shrink_0()
            .min_h_0()
            .h_full()
            .bg(p.bg_0)
            .flex()
            .flex_col()
            .child(
                div()
                    .w_full()
                    .px(px(metrics.pane_px))
                    .py(px(7.))
                    .border_b_1()
                    .border_color(p.line)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_semibold()
                            .text_color(p.ink_1)
                            .child("Sessions"),
                    )
                    .child(self.render_pane_width_stepper(
                        p,
                        DividerSide::Left,
                        eff.left_px,
                        viewport_w,
                        cx,
                    )),
            )
            .child(filter_bar)
            .child(
                div()
                    .id("layout-sessions-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .child(list),
            )
            .child(
                div()
                    .w_full()
                    .px(px(metrics.pane_px))
                    .py(px(6.))
                    .border_t_1()
                    .border_color(p.line)
                    .text_size(px(11.))
                    .text_color(p.ink_3)
                    .truncate()
                    .child(footer_label),
            )
    }

    fn render_layout_inspector_pane(
        &self,
        p: &OledPalette,
        metrics: &LayoutDensityMetrics,
        eff: &EffectiveLayoutWidths,
        viewport_w: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let session = self.state.layout.selected_session();
        let selected_model = self.state.selected_model();
        let message_count = self.state.messages.len();
        let running = self.state.active_run.is_some();

        let body = div()
            .w_full()
            .px(px(metrics.pane_px))
            .py(px(metrics.pane_py))
            .flex()
            .flex_col()
            .gap(px(metrics.pane_gap))
            // Sample workspace context card
            .child(
                div()
                    .w_full()
                    .rounded(px(9.))
                    .bg(p.bg_1)
                    .border_1()
                    .border_color(p.line)
                    .px(px(metrics.inspector_card_px))
                    .py(px(metrics.inspector_card_py))
                    .flex()
                    .flex_col()
                    .gap(px(metrics.inspector_row_gap))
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
                                    .child("Workspace"),
                            )
                            .child(status_badge(p, "Sample", BadgeTone::Neutral)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .min_w_0()
                            .child(
                                svg()
                                    .path("icons/folder.svg")
                                    .size(px(12.5))
                                    .text_color(p.ink_3),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(p.ink_1)
                                    .child(session.project),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .min_w_0()
                            .child(
                                svg()
                                    .path("icons/branch.svg")
                                    .size(px(12.5))
                                    .text_color(p.ink_3),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .text_size(px(11.5))
                                    .text_color(p.ink_2)
                                    .child(session.branch),
                            ),
                    ),
            )
            // Live composer state card
            .child(
                div()
                    .w_full()
                    .rounded(px(9.))
                    .bg(p.bg_1)
                    .border_1()
                    .border_color(p.line)
                    .px(px(metrics.inspector_card_px))
                    .py(px(metrics.inspector_card_py))
                    .flex()
                    .flex_col()
                    .gap(px(metrics.inspector_row_gap))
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
                                    .child("Session state"),
                            )
                            .child(status_badge(
                                p,
                                if running { "Simulating" } else { "Live" },
                                if running {
                                    BadgeTone::Accent
                                } else {
                                    BadgeTone::Success
                                },
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.ink_3)
                                    .child("Selected model"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .min_w_0()
                                    .child(
                                        svg()
                                            .path(provider_svg_path(selected_model.provider))
                                            .size(px(12.5))
                                            .text_color(p.provider_color(selected_model.provider)),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .flex_1()
                                            .truncate()
                                            .text_size(px(12.))
                                            .font_medium()
                                            .text_color(p.ink_1)
                                            .child(selected_model.display_name.clone()),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(p.ink_3)
                                    .child("Mode"),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_medium()
                                    .text_color(p.ink_1)
                                    .child(self.state.composer_mode.label()),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(p.ink_3)
                                    .child("Messages"),
                            )
                            .child(
                                div()
                                    .id("inspector-message-count")
                                    .text_size(px(12.))
                                    .font_medium()
                                    .text_color(p.ink_1)
                                    .child(format!("{message_count}")),
                            ),
                    ),
            )
            // Live layout geometry & shared theme readout
            .child(
                div()
                    .w_full()
                    .rounded(px(9.))
                    .bg(p.bg_1)
                    .border_1()
                    .border_color(p.line)
                    .px(px(metrics.inspector_card_px))
                    .py(px(metrics.inspector_card_py))
                    .flex()
                    .flex_col()
                    .gap(px(metrics.inspector_row_gap))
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
                                    .child("Layout geometry"),
                            )
                            .when(eff.clamped, |d| {
                                d.child(status_badge(p, "Clamped", BadgeTone::Warning))
                            }),
                    )
                    .child(inspector_kv_row(
                        p,
                        "Density",
                        self.state.layout.density.label().to_string(),
                    ))
                    .child(inspector_kv_row(
                        p,
                        "Center",
                        format!("{} px", eff.center_px.round() as i32),
                    ))
                    .child(inspector_kv_row(
                        p,
                        "Theme",
                        format!(
                            "{} · {}",
                            self.state.appearance.theme.label(),
                            self.state.accent_label()
                        ),
                    )),
            );

        div()
            .id("layout-inspector-pane")
            .w(px(eff.right_px))
            .flex_shrink_0()
            .min_h_0()
            .h_full()
            .bg(p.bg_0)
            .flex()
            .flex_col()
            .child(
                div()
                    .w_full()
                    .px(px(metrics.pane_px))
                    .py(px(7.))
                    .border_b_1()
                    .border_color(p.line)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_semibold()
                            .text_color(p.ink_1)
                            .child("Inspector"),
                    )
                    .child(self.render_pane_width_stepper(
                        p,
                        DividerSide::Right,
                        eff.right_px,
                        viewport_w,
                        cx,
                    )),
            )
            .child(
                div()
                    .id("layout-inspector-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .child(body),
            )
            .child(
                div()
                    .w_full()
                    .px(px(metrics.pane_px))
                    .py(px(6.))
                    .border_t_1()
                    .border_color(p.line)
                    .text_size(px(11.))
                    .text_color(p.ink_3)
                    .truncate()
                    .child("Read-only inspector"),
            )
    }
}

fn inspector_kv_row(p: &OledPalette, key: &'static str, value: String) -> Div {
    div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(div().text_size(px(11.5)).text_color(p.ink_3).child(key))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(px(11.5))
                .text_color(p.ink_2)
                .child(value),
        )
}
