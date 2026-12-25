//! Synchronized side-by-side workspace layout comparison mounted inside Motion Lab.
//!
//! Compares Mu's current flat docked Sidebar/Inspector panes against elevated inset
//! floating sheets, with both layouts keeping the centered chat and composer in the
//! free space between open panels, driven by two shared `SidebarTrack` instances.

use std::time::Instant;

use gpui_kit::{
    AnyElement, BoxShadow, Context, Div, InteractiveElement as _, IntoElement, ParentElement as _,
    Rgba, Stateful, StatefulInteractiveElement as _, Styled, component::StyledExt as _, div, point,
    prelude::FluentBuilder as _, px, rgba, svg,
};

use super::{ShellMotionMode, SidebarTrack as FluidSidebarTrack};
use crate::{
    PlaygroundApp,
    ui::motion::{MotionSpec, SidebarTrack},
    ui::palette::OledPalette,
    ui::primitives::{ButtonVariant, action_button_colors, surface_card},
};

const STAGE_H_PX: f32 = 204.0;
const TOP_BAR_H_PX: f32 = 24.0;
const SIDEBAR_W_PX: f32 = 72.0;
const INSPECTOR_W_PX: f32 = 76.0;
const CHAT_COL_MAX_W_PX: f32 = 184.0;
const FLOATING_INSET_PX: f32 = 6.0;
// Scaled representation of the 18px floating sheet radius so the silhouette reads clearly at miniature size.
const FLOATING_SHEET_RADIUS_PX: f32 = 9.0;
const FLOATING_OFFSCREEN_PAD_PX: f32 = 12.0;

fn with_alpha(mut color: Rgba, alpha: f32) -> Rgba {
    color.a = alpha.clamp(0.0, 1.0);
    color
}

fn floating_shadow(progress: f32, is_left: bool, is_light: bool) -> Vec<BoxShadow> {
    let alpha = ((if is_light { 0.14 } else { 0.42 } * progress.clamp(0.0, 1.0)) * 255.0).round()
        as u32;
    let dx = if is_left { 3.0 } else { -3.0 };
    vec![BoxShadow {
        color: rgba(alpha).into(),
        offset: point(px(dx), px(4.0)),
        blur_radius: px(12.0),
        spread_radius: px(0.0),
        inset: false,
    }]
}

fn pill_bar(width_px: f32, height_px: f32, color: Rgba) -> Div {
    div()
        .w(px(width_px))
        .h(px(height_px))
        .rounded_full()
        .bg(color)
}

fn toggle_button(
    id: &'static str,
    p: &OledPalette,
    icon_path: &'static str,
    label: &'static str,
    active: bool,
) -> Stateful<Div> {
    let variant = if active {
        ButtonVariant::AccentSoft
    } else {
        ButtonVariant::Secondary
    };
    let (bg, fg, border, hover_bg) = action_button_colors(p, variant);
    let focus_ring = p.signal;

    div()
        .id(id)
        .flex_shrink_0()
        .h(px(28.))
        .px(px(10.))
        .rounded(px(6.))
        .bg(bg)
        .text_color(fg)
        .text_size(px(12.))
        .font_medium()
        .when_some(border, |d, b| d.border_1().border_color(b))
        .flex()
        .items_center()
        .gap_1p5()
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .active(|s| s.opacity(0.8))
        .focus_visible(move |s| s.border_1().border_color(focus_ring))
        .child(svg().path(icon_path).size(px(12.)).text_color(fg))
        .child(label)
}

fn mini_top_bar(p: &OledPalette, sidebar_open: bool, inspector_open: bool) -> Div {
    div()
        .w_full()
        .h(px(TOP_BAR_H_PX))
        .flex_shrink_0()
        .px(px(7.))
        .bg(p.bg_0)
        .border_b_1()
        .border_color(p.line)
        .flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .child(
                    svg()
                        .path("icons/sidebar.svg")
                        .size(px(10.))
                        .text_color(if sidebar_open { p.signal } else { p.ink_3 }),
                )
                .child(
                    svg()
                        .path("icons/compose.svg")
                        .size(px(9.))
                        .text_color(p.ink_3),
                )
                .child(pill_bar(48., 4., with_alpha(p.ink_2, 0.45))),
        )
        .child(
            svg()
                .path("icons/files.svg")
                .size(px(10.))
                .text_color(if inspector_open { p.signal } else { p.ink_3 }),
        )
}

fn mini_sidebar_content(p: &OledPalette) -> Div {
    let rows: [(bool, f32, f32); 4] = [
        (true, 36., 22.),
        (false, 40., 26.),
        (false, 30., 18.),
        (false, 34., 20.),
    ];

    div()
        .w_full()
        .h_full()
        .p(px(6.))
        .flex()
        .flex_col()
        .justify_between()
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(
                    div()
                        .h(px(14.))
                        .px(px(4.))
                        .rounded(px(4.))
                        .bg(p.bg_0)
                        .border_1()
                        .border_color(p.line)
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(
                            svg()
                                .path("icons/search.svg")
                                .size(px(8.))
                                .text_color(p.ink_3),
                        )
                        .child(div().flex_1().h(px(3.)).rounded_full().bg(p.line_strong)),
                )
                .child(div().flex().flex_col().gap(px(3.)).children(rows.into_iter().map(
                    |(active, primary_w, secondary_w)| {
                        div()
                            .w_full()
                            .px(px(4.))
                            .py(px(4.))
                            .rounded(px(4.))
                            .when(active, |d| d.bg(p.signal_soft))
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                div()
                                    .w(px(2.))
                                    .h(px(10.))
                                    .rounded_full()
                                    .bg(if active { p.signal } else { p.line_strong }),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.5))
                                    .child(pill_bar(
                                        primary_w,
                                        3.5,
                                        if active {
                                            with_alpha(p.ink_1, 0.85)
                                        } else {
                                            with_alpha(p.ink_2, 0.45)
                                        },
                                    ))
                                    .child(pill_bar(
                                        secondary_w,
                                        2.5,
                                        with_alpha(p.ink_3, if active { 0.6 } else { 0.3 }),
                                    )),
                            )
                    },
                ))),
        )
        .child(
            div()
                .pt(px(4.))
                .border_t_1()
                .border_color(p.line)
                .flex()
                .items_center()
                .gap(px(4.))
                .child(
                    svg()
                        .path("icons/settings.svg")
                        .size(px(9.))
                        .text_color(p.ink_3),
                )
                .child(pill_bar(28., 3., with_alpha(p.ink_3, 0.45))),
        )
}

fn mini_inspector_content(p: &OledPalette) -> Div {
    let files: [(Rgba, f32); 3] = [
        (p.diff_add_fg, 34.),
        (p.signal, 28.),
        (p.diff_add_fg, 38.),
    ];

    div()
        .w_full()
        .h_full()
        .p(px(6.))
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .pb(px(5.))
                .border_b_1()
                .border_color(p.line)
                .flex()
                .items_center()
                .gap(px(4.))
                .child(
                    div()
                        .size(px(16.))
                        .rounded(px(4.))
                        .bg(p.signal_soft)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            svg()
                                .path("icons/files.svg")
                                .size(px(9.))
                                .text_color(p.signal_soft_fg),
                        ),
                )
                .child(
                    svg()
                        .path("icons/browser.svg")
                        .size(px(9.))
                        .text_color(p.ink_3),
                )
                .child(
                    svg()
                        .path("icons/terminal.svg")
                        .size(px(9.))
                        .text_color(p.ink_3),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .children(files.into_iter().map(|(dot, width)| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(div().size(px(4.)).rounded_full().bg(dot))
                        .child(pill_bar(width, 3.5, with_alpha(p.ink_2, 0.55)))
                })),
        )
        .child(
            div()
                .flex_1()
                .w_full()
                .rounded(px(5.))
                .bg(p.bg_0)
                .border_1()
                .border_color(p.line)
                .p(px(5.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .w_full()
                        .px(px(3.))
                        .py(px(2.))
                        .rounded(px(2.))
                        .bg(p.diff_add_bg)
                        .child(pill_bar(34., 3., with_alpha(p.diff_add_fg, 0.85))),
                )
                .child(
                    div()
                        .w_full()
                        .px(px(3.))
                        .py(px(2.))
                        .rounded(px(2.))
                        .bg(p.diff_del_bg)
                        .child(pill_bar(26., 3., with_alpha(p.diff_del_fg, 0.85))),
                )
                .child(pill_bar(40., 3., with_alpha(p.ink_3, 0.4)))
                .child(pill_bar(30., 3., with_alpha(p.ink_3, 0.3))),
        )
}

fn mini_chat_workspace(p: &OledPalette) -> Div {
    div()
        .w_full()
        .max_w(px(CHAT_COL_MAX_W_PX))
        .mx_auto()
        .h_full()
        .px(px(10.))
        .pt(px(8.))
        .pb(px(7.))
        .flex()
        .flex_col()
        .justify_between()
        .gap(px(6.))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(7.))
                // User bubble (right-aligned)
                .child(
                    div().w_full().flex().justify_end().child(
                        div()
                            .rounded(px(7.))
                            .bg(p.bg_2)
                            .border_1()
                            .border_color(p.line)
                            .px(px(7.))
                            .py(px(5.))
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .child(pill_bar(58., 3.5, with_alpha(p.ink_1, 0.75)))
                            .child(pill_bar(36., 3.5, with_alpha(p.ink_2, 0.45))),
                    ),
                )
                // Assistant turn (left-aligned): tool chip + prose lines + code snippet
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .child(
                                    div()
                                        .px(px(5.))
                                        .py(px(2.))
                                        .rounded_full()
                                        .bg(p.signal_soft)
                                        .flex()
                                        .items_center()
                                        .gap(px(3.))
                                        .child(
                                            svg()
                                                .path("icons/bolt.svg")
                                                .size(px(8.))
                                                .text_color(p.signal_soft_fg),
                                        )
                                        .child(pill_bar(
                                            42.,
                                            3.,
                                            with_alpha(p.signal_soft_fg, 0.8),
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px(3.5))
                                .rounded_full()
                                .bg(with_alpha(p.ink_2, 0.52)),
                        )
                        .child(pill_bar(86., 3.5, with_alpha(p.ink_2, 0.38)))
                        .child(
                            div()
                                .w_full()
                                .rounded(px(5.))
                                .bg(p.bg_1)
                                .border_1()
                                .border_color(p.line)
                                .px(px(6.))
                                .py(px(5.))
                                .flex()
                                .flex_col()
                                .gap(px(3.5))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .child(pill_bar(24., 3., with_alpha(p.syn_keyword, 0.85)))
                                        .child(pill_bar(42., 3., with_alpha(p.syn_type, 0.75))),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .child(pill_bar(18., 3., with_alpha(p.ink_3, 0.5)))
                                        .child(pill_bar(36., 3., with_alpha(p.syn_string, 0.8))),
                                ),
                        ),
                ),
        )
        // Mu composer card
        .child(
            div()
                .w_full()
                .h(px(32.))
                .flex_shrink_0()
                .rounded(px(8.))
                .bg(p.bg_1)
                .border_1()
                .border_color(p.line_strong)
                .px(px(7.))
                .py(px(5.))
                .flex()
                .flex_col()
                .justify_between()
                .child(pill_bar(62., 3.5, with_alpha(p.ink_3, 0.45)))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .h(px(10.))
                                .px(px(4.))
                                .rounded_full()
                                .bg(p.bg_2)
                                .border_1()
                                .border_color(p.line)
                                .flex()
                                .items_center()
                                .gap(px(3.))
                                .child(div().size(px(4.)).rounded_full().bg(p.signal))
                                .child(pill_bar(24., 2.5, with_alpha(p.ink_2, 0.65))),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .child(
                                    svg()
                                        .path("icons/attach.svg")
                                        .size(px(8.5))
                                        .text_color(p.ink_3),
                                )
                                .child(
                                    div()
                                        .size(px(12.))
                                        .rounded_full()
                                        .bg(p.ink_1)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(
                                            svg()
                                                .path("icons/arrow-up.svg")
                                                .size(px(7.))
                                                .text_color(p.bg_0),
                                        ),
                                ),
                        ),
                ),
        )
}

fn preview_column(
    p: &OledPalette,
    title: &'static str,
    caption: &'static str,
    stage: Div,
) -> Div {
    div()
        .flex_1()
        .min_w(px(280.))
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(1.))
                .child(
                    div()
                        .text_size(px(12.))
                        .font_semibold()
                        .text_color(p.ink_1)
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(p.ink_2)
                        .child(caption),
                ),
        )
        .child(stage)
}

fn card_header(p: &OledPalette, title: &str, helper: &str) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            div()
                .font_semibold()
                .text_size(px(13.))
                .text_color(p.ink_1)
                .child(title.to_string()),
        )
        .child(
            div()
                .text_size(px(11.5))
                .text_color(p.ink_2)
                .child(helper.to_string()),
        )
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

struct ComparePaneTrack {
    shared: SidebarTrack,
    fluid: FluidSidebarTrack,
}

impl ComparePaneTrack {
    fn settled(open: bool) -> Self {
        Self {
            shared: SidebarTrack::settled(open),
            fluid: FluidSidebarTrack::settled(open, ShellMotionMode::Fluid),
        }
    }

    fn target_open(&self) -> bool {
        self.shared.target_open()
    }

    fn set_open(&mut self, open: bool, now: Instant, motion: MotionSpec) {
        self.shared.set_open(open, now, motion);
        self.fluid
            .set_open(open, now, ShellMotionMode::Fluid, motion.is_reduced());
    }

    fn sample(&self, now: Instant, motion: MotionSpec) -> f32 {
        let reduced = motion.is_reduced();
        if reduced {
            self.shared.sample(now, motion)
        } else {
            self.fluid.sample(now, reduced).clamp(0.0, 1.0)
        }
    }

    fn is_animating(&self, now: Instant, motion: MotionSpec) -> bool {
        let reduced = motion.is_reduced();
        if reduced {
            self.shared.is_animating(now, motion)
        } else {
            self.fluid.is_animating(now, reduced)
        }
    }
}

pub(super) struct WorkspaceCompareState {
    sidebar: ComparePaneTrack,
    inspector: ComparePaneTrack,
}

impl Default for WorkspaceCompareState {
    fn default() -> Self {
        Self {
            sidebar: ComparePaneTrack::settled(true),
            inspector: ComparePaneTrack::settled(true),
        }
    }
}

impl WorkspaceCompareState {
    pub(super) fn toggle_sidebar(&mut self, now: Instant, motion: MotionSpec) {
        let next = !self.sidebar.target_open();
        self.sidebar.set_open(next, now, motion);
    }

    pub(super) fn toggle_inspector(&mut self, now: Instant, motion: MotionSpec) {
        let next = !self.inspector.target_open();
        self.inspector.set_open(next, now, motion);
    }

    pub(super) fn is_animating(&self, now: Instant, motion: MotionSpec) -> bool {
        self.sidebar.is_animating(now, motion) || self.inspector.is_animating(now, motion)
    }

    pub(super) fn render(
        &self,
        p: &OledPalette,
        panel_bg: Rgba,
        now: Instant,
        motion: MotionSpec,
        cx: &mut Context<PlaygroundApp>,
    ) -> AnyElement {
        let reduced = motion.is_reduced();
        let sidebar_u = self.sidebar.sample(now, motion);
        let inspector_u = self.inspector.sample(now, motion);
        let sidebar_open = self.sidebar.target_open();
        let inspector_open = self.inspector.target_open();

        let helper = if reduced {
            "Motion is off. Toggle either panel to compare layouts."
        } else {
            "Toggle either panel to compare the same motion."
        };

        let controls = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1p5()
            .child(
                toggle_button(
                    "motion-lab-compare-sidebar",
                    p,
                    "icons/sidebar.svg",
                    "Sidebar",
                    sidebar_open,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    let motion = this.state.motion_spec();
                    this.motion_lab
                        .compare_demo
                        .toggle_sidebar(Instant::now(), motion);
                    cx.notify();
                })),
            )
            .child(
                toggle_button(
                    "motion-lab-compare-inspector",
                    p,
                    "icons/files.svg",
                    "Inspector",
                    inspector_open,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    let motion = this.state.motion_spec();
                    this.motion_lab
                        .compare_demo
                        .toggle_inspector(Instant::now(), motion);
                    cx.notify();
                })),
            );

        let current_stage = self.render_current_stage(
            p,
            sidebar_u,
            inspector_u,
            sidebar_open,
            inspector_open,
        );
        let floating_stage = self.render_floating_stage(
            p,
            panel_bg,
            sidebar_u,
            inspector_u,
            sidebar_open,
            inspector_open,
        );

        let hint = div()
            .text_size(px(11.5))
            .text_color(p.ink_2)
            .child("Choose Open Full-Window Lab above to try both layouts at full size.");

        surface_card(p, false, px(10.))
            .px_3()
            .py_2p5()
            .flex()
            .flex_col()
            .gap_2p5()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(card_header(p, "Workspace layout", helper))
                    .child(controls),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .gap_3()
                    .child(preview_column(
                        p,
                        "Current",
                        "Docked panels sit flush with the window.",
                        current_stage,
                    ))
                    .child(preview_column(
                        p,
                        "Floating",
                        "Inset panels leave room for chat.",
                        floating_stage,
                    )),
            )
            .child(hint)
            .into_any_element()
    }

    fn render_current_stage(
        &self,
        p: &OledPalette,
        sidebar_u: f32,
        inspector_u: f32,
        sidebar_open: bool,
        inspector_open: bool,
    ) -> Div {
        let left_clip_w = SIDEBAR_W_PX * sidebar_u;
        let left_shift_x = left_clip_w - SIDEBAR_W_PX;
        let right_clip_w = INSPECTOR_W_PX * inspector_u;

        div()
            .w_full()
            .h(px(STAGE_H_PX))
            .rounded(px(8.))
            .bg(p.bg_0)
            .border_1()
            .border_color(p.line)
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(mini_top_bar(p, sidebar_open, inspector_open))
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .overflow_hidden()
                    .flex()
                    .flex_row()
                    .when(sidebar_u > 0.001, |d| {
                        d.child(
                            div()
                                .w(px(left_clip_w))
                                .h_full()
                                .flex_shrink_0()
                                .overflow_hidden()
                                .child(
                                    div()
                                        .ml(px(left_shift_x))
                                        .w(px(SIDEBAR_W_PX))
                                        .h_full()
                                        .bg(p.bg_1)
                                        .border_r_1()
                                        .border_color(p.line)
                                        .child(mini_sidebar_content(p)),
                                ),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_hidden()
                            .bg(p.bg_0)
                            .child(mini_chat_workspace(p)),
                    )
                    .when(inspector_u > 0.001, |d| {
                        d.child(
                            div()
                                .w(px(right_clip_w))
                                .h_full()
                                .flex_shrink_0()
                                .overflow_hidden()
                                .child(
                                    div()
                                        .w(px(INSPECTOR_W_PX))
                                        .h_full()
                                        .bg(p.bg_1)
                                        .border_l_1()
                                        .border_color(p.line)
                                        .child(mini_inspector_content(p)),
                                ),
                        )
                    }),
            )
    }

    fn render_floating_stage(
        &self,
        p: &OledPalette,
        panel_bg: Rgba,
        sidebar_u: f32,
        inspector_u: f32,
        sidebar_open: bool,
        inspector_open: bool,
    ) -> Div {
        let left_x = lerp(
            -SIDEBAR_W_PX - FLOATING_OFFSCREEN_PAD_PX,
            FLOATING_INSET_PX,
            sidebar_u,
        );
        let right_x = lerp(
            -INSPECTOR_W_PX - FLOATING_OFFSCREEN_PAD_PX,
            FLOATING_INSET_PX,
            inspector_u,
        );
        let left_reserve_w = ((SIDEBAR_W_PX + FLOATING_INSET_PX) * sidebar_u)
            .max(left_x + SIDEBAR_W_PX)
            .max(0.0);
        let right_reserve_w = ((INSPECTOR_W_PX + FLOATING_INSET_PX) * inspector_u)
            .max(right_x + INSPECTOR_W_PX)
            .max(0.0);

        div()
            .w_full()
            .h(px(STAGE_H_PX))
            .rounded(px(8.))
            .bg(p.bg_0)
            .border_1()
            .border_color(p.line)
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(mini_top_bar(p, sidebar_open, inspector_open))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .w_full()
                    .overflow_hidden()
                    .bg(p.bg_0)
                    // Chat and composer centered in the free space between inset sheets
                    .child(
                        div()
                            .size_full()
                            .overflow_hidden()
                            .flex()
                            .flex_row()
                            .when(left_reserve_w > 0.001, |d| {
                                d.child(div().w(px(left_reserve_w)).h_full().flex_shrink_0())
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .h_full()
                                    .overflow_hidden()
                                    .child(mini_chat_workspace(p)),
                            )
                            .when(right_reserve_w > 0.001, |d| {
                                d.child(div().w(px(right_reserve_w)).h_full().flex_shrink_0())
                            }),
                    )
                    // Elevated left floating sheet (slides whole pane, fixed width)
                    .when(sidebar_u > 0.001, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(FLOATING_INSET_PX))
                                .bottom(px(FLOATING_INSET_PX))
                                .left(px(left_x))
                                .w(px(SIDEBAR_W_PX))
                                .rounded(px(FLOATING_SHEET_RADIUS_PX))
                                .bg(panel_bg)
                                .border_1()
                                .border_color(p.line_strong)
                                .overflow_hidden()
                                .shadow(floating_shadow(sidebar_u, true, p.is_light))
                                .occlude()
                                .child(mini_sidebar_content(p)),
                        )
                    })
                    // Elevated right floating sheet (slides whole pane, fixed width)
                    .when(inspector_u > 0.001, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(FLOATING_INSET_PX))
                                .bottom(px(FLOATING_INSET_PX))
                                .right(px(right_x))
                                .w(px(INSPECTOR_W_PX))
                                .rounded(px(FLOATING_SHEET_RADIUS_PX))
                                .bg(panel_bg)
                                .border_1()
                                .border_color(p.line_strong)
                                .overflow_hidden()
                                .shadow(floating_shadow(inspector_u, false, p.is_light))
                                .occlude()
                                .child(mini_inspector_content(p)),
                        )
                    }),
            )
    }
}
