use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::{
    AnyElement, AppContext as _, Context, Div, ElementId, Entity, InteractiveElement as _,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _,
    Rgba, SharedString, StatefulInteractiveElement as _, Styled, Subscription, Window, canvas,
    component::{
        StyledExt as _,
        input::{Input, InputEvent, InputState},
        scroll::ScrollableElement as _,
    },
    div, prelude::FluentBuilder as _, px, rgb, svg,
};

use super::MuApp;
use crate::config::{AppearanceSettings, Surface};
use crate::ui::palette::{
    ACCENT_PRESETS, OledPalette, accent_label_ink, apply_gpui_theme, parse_hex_rgb,
};
use crate::ui::theme_studio::{
    RgbChannel, RgbTrackBounds, SurfaceContrastReport, ThemeStudioState, WCAG_AA_NORMAL_TEXT,
    best_contrast_ink,
};

pub(super) struct ThemeStudioOverlay {
    pub(super) open: bool,
    pub(super) state: ThemeStudioState,
    pub(super) hex_input: Entity<InputState>,
    pub(super) hex_syncing: bool,
    pub(super) rgb_track_bounds: Rc<Cell<[Option<RgbTrackBounds>; 3]>>,
}

impl ThemeStudioOverlay {
    pub(super) fn new(
        appearance: &AppearanceSettings,
        window: &mut Window,
        cx: &mut Context<MuApp>,
        subscriptions: &mut Vec<Subscription>,
    ) -> Self {
        let state = ThemeStudioState::from_appearance(appearance);
        let initial_hex = state.hex_input.clone();
        let hex_input = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder("#F75275");
            input.set_value(initial_hex, window, cx);
            input
        });

        subscriptions.push(cx.subscribe_in(
            &hex_input,
            window,
            |this, input_state, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    if this.theme_studio.hex_syncing {
                        return;
                    }
                    let raw = input_state.read(cx).value().to_string();
                    this.theme_studio.state.set_hex_input(&raw);
                    this.theme_studio
                        .state
                        .refresh_unsaved_draft(&this.config.appearance);
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    if this.theme_studio.state.normalize_hex_input_if_valid() {
                        this.sync_theme_studio_hex_input(window, cx);
                    }
                    cx.notify();
                }
                _ => {}
            },
        ));

        Self {
            open: false,
            state,
            hex_input,
            hex_syncing: false,
            rgb_track_bounds: Rc::new(Cell::new([None; 3])),
        }
    }

    pub(super) fn close(&mut self) {
        self.open = false;
        self.state.end_rgb_drag();
    }
}

impl MuApp {
    pub(super) fn open_theme_studio(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Sync from Settings/palette unless the user actually edited the draft in Studio.
        if self
            .theme_studio
            .state
            .sync_from_appearance_if_clean(&self.config.appearance)
        {
            self.sync_theme_studio_hex_input(window, cx);
        } else {
            self.theme_studio
                .state
                .refresh_unsaved_draft(&self.config.appearance);
        }
        self.clear_suggestions();
        self.selected_node_id = None;
        self.palette_open = false;
        self.palette_state.close();
        self.theme_studio.open = true;
        // Otherwise keystrokes keep going to the Settings search box behind the overlay.
        self.theme_studio
            .hex_input
            .update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    pub(super) fn close_theme_studio(&mut self, cx: &mut Context<Self>) {
        self.theme_studio.close();
        cx.notify();
    }

    fn sync_theme_studio_hex_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let value = self.theme_studio.state.hex_input.clone();
        self.theme_studio.hex_syncing = true;
        self.theme_studio
            .hex_input
            .update(cx, |input, cx| input.set_value(value, window, cx));
        self.theme_studio.hex_syncing = false;
    }

    fn select_theme_surface(&mut self, theme: Surface, cx: &mut Context<Self>) {
        if self.theme_studio.state.select_surface(theme) {
            self.theme_studio
                .state
                .refresh_unsaved_draft(&self.config.appearance);
            cx.notify();
        }
    }

    fn select_theme_preset(&mut self, hex: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.theme_studio.state.select_preset(hex) {
            self.theme_studio
                .state
                .refresh_unsaved_draft(&self.config.appearance);
            self.sync_theme_studio_hex_input(window, cx);
            cx.notify();
        }
    }

    fn begin_theme_rgb_drag(
        &mut self,
        ch: RgbChannel,
        x_px: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(track) = self.theme_studio.rgb_track_bounds.get()[ch.index()] else {
            return;
        };
        if self.theme_studio.state.begin_rgb_drag(ch, track, x_px) {
            self.theme_studio
                .state
                .refresh_unsaved_draft(&self.config.appearance);
            self.sync_theme_studio_hex_input(window, cx);
        }
        cx.notify();
    }

    fn update_theme_rgb_drag(&mut self, x_px: f32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.theme_studio.state.active_rgb_drag else {
            return;
        };
        let latest_track = self.theme_studio.rgb_track_bounds.get()[drag.channel.index()];
        if self.theme_studio.state.update_rgb_drag(x_px, latest_track) {
            self.theme_studio
                .state
                .refresh_unsaved_draft(&self.config.appearance);
            self.sync_theme_studio_hex_input(window, cx);
            cx.notify();
        }
    }

    fn end_theme_rgb_drag(&mut self, cx: &mut Context<Self>) {
        if self.theme_studio.state.end_rgb_drag() {
            cx.notify();
        }
    }

    fn step_theme_rgb_channel(
        &mut self,
        ch: RgbChannel,
        delta: i16,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.theme_studio.state.step_rgb_channel(ch, delta) {
            self.theme_studio
                .state
                .refresh_unsaved_draft(&self.config.appearance);
            self.sync_theme_studio_hex_input(window, cx);
            cx.notify();
        }
    }

    fn revert_theme_studio(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.theme_studio.state.revert_to(&self.config.appearance);
        self.sync_theme_studio_hex_input(window, cx);
        cx.notify();
    }

    fn apply_theme_studio(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.theme_studio.state.apply_to(&mut self.config.appearance) {
            self.sync_theme_studio_hex_input(window, cx);
            let applied_hex = self.config.appearance.accent_hex.clone();
            self.accent_hex_input
                .update(cx, |s, cx| s.set_value(applied_hex, window, cx));
            apply_gpui_theme(&self.config.appearance, cx);
            let _ = self.save_config();
            cx.notify();
        }
    }

    pub(super) fn render_theme_studio_overlay(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let vis = self.theme_studio_overlay.last_visuals();
        if !vis.visible {
            return None;
        }
        let interactive = vis.interactive;

        let p = self.palette();
        let viewport_w: f32 = window.viewport_size().width.into();
        let wide_grid = viewport_w >= 960.0;
        let editor_w = if wide_grid { 292.0 } else { 264.0 };
        let is_dragging = self.theme_studio.state.active_rgb_drag.is_some();

        let studio = &self.theme_studio.state;
        let active = &self.config.appearance;
        let is_dirty = studio.is_dirty(active);
        let has_error = studio.input_error.is_some();
        let status_text = if has_error {
            "Invalid hex"
        } else if is_dirty {
            "Draft changes"
        } else {
            "In sync"
        };
        let (status_bg, status_fg) = if has_error {
            (p.diff_del_bg, p.diff_del_fg)
        } else if is_dirty {
            (p.signal_soft, accent_label_ink(&p))
        } else {
            (p.bg_2, p.ink_2)
        };
        let hover_bg = p.hover;

        Some(
            div()
                .id("theme-studio-overlay")
                .absolute()
                .inset_0()
                .top(px(vis.slide_y_px))
                .opacity(vis.opacity)
                .bg(p.bg_0)
                .flex()
                .flex_col()
                .when(interactive && is_dragging, |d| d.cursor_ew_resize())
                .when(interactive, |d| {
                    d.occlude()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                        .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                            if this.theme_studio.state.active_rgb_drag.is_none() {
                                return;
                            }
                            if ev.pressed_button != Some(MouseButton::Left) {
                                this.end_theme_rgb_drag(cx);
                                return;
                            }
                            this.update_theme_rgb_drag(ev.position.x.into(), window, cx);
                        }))
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(|this, _: &MouseUpEvent, _, cx| {
                                this.end_theme_rgb_drag(cx);
                            }),
                        )
                        .on_mouse_up_out(
                            MouseButton::Left,
                            cx.listener(|this, _: &MouseUpEvent, _, cx| {
                                this.end_theme_rgb_drag(cx);
                            }),
                        )
                })
                // Overlay top bar
                .child(
                    div()
                        .h(px(44.))
                        .w_full()
                        .flex_shrink_0()
                        .px_4()
                        .bg(p.bg_1)
                        .border_b_1()
                        .border_color(p.line)
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    svg()
                                        .path("icons/palette.svg")
                                        .size(px(14.))
                                        .text_color(p.ink_2),
                                )
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .font_semibold()
                                        .text_color(p.ink_1)
                                        .child("Theme Studio"),
                                )
                                .child(
                                    div()
                                        .px(px(6.))
                                        .py(px(1.5))
                                        .rounded(crate::ui::palette::corner(4.))
                                        .bg(status_bg)
                                        .text_size(px(10.5))
                                        .font_medium()
                                        .text_color(status_fg)
                                        .child(status_text),
                                ),
                        )
                        .child(
                            div()
                                .id("close-theme-studio-btn")
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(crate::ui::palette::corner(6.))
                                .bg(p.bg_0)
                                .border_1()
                                .border_color(p.line_strong)
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .cursor_pointer()
                                .hover(move |s| s.bg(hover_bg))
                                .active(|s| s.opacity(0.78))
                                .when(interactive, |d| {
                                    d.on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, window, cx| {
                                            window.prevent_default();
                                            cx.stop_propagation();
                                            this.close_theme_studio(cx);
                                        }),
                                    )
                                })
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .font_medium()
                                        .text_color(p.ink_1)
                                        .child("Close"),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(p.ink_3)
                                        .child("Esc"),
                                ),
                        ),
                )
                // Main two-pane body
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .w_full()
                        .flex()
                        .child(self.render_theme_editor_pane(&p, editor_w, wide_grid, cx))
                        .child(self.render_theme_comparison_pane(&p, wide_grid, cx)),
                )
                .into_any_element(),
        )
    }

    fn render_theme_editor_pane(
        &self,
        p: &OledPalette,
        width_px: f32,
        wide_grid: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let interactive = self.theme_studio_overlay.last_visuals().interactive;
        let studio = &self.theme_studio.state;
        let active = &self.config.appearance;
        let rad = px(6.);
        let hover_bg = p.hover;
        let draft_rgb = studio.last_valid_rgb;
        let draft_hex = studio.draft_accent_hex();
        let draft_rgba = draft_rgb.to_rgba();
        let can_apply = studio.can_apply(active);
        let is_dirty = studio.is_dirty(active);
        let has_error = studio.input_error.is_some();

        let editor_pad = if wide_grid { px(14.) } else { px(10.) };
        let editor_gap = if wide_grid { px(14.) } else { px(10.) };

        div()
            .id("theme-editor-pane")
            .w(px(width_px))
            .flex_shrink_0()
            .h_full()
            .bg(p.bg_1)
            .border_r_1()
            .border_color(p.line)
            .overflow_y_scrollbar()
            .child(
                div()
                    .w_full()
                    .p(editor_pad)
                    .flex()
                    .flex_col()
                    .gap(editor_gap)
                    // Named accent presets
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(editor_label(p, "Accent presets"))
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(p.ink_3)
                                            .child(studio.draft_accent_label()),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_1()
                                    .children(ACCENT_PRESETS.into_iter().map(|(name, hex)| {
                                        let selected = !has_error
                                            && draft_hex.eq_ignore_ascii_case(hex);
                                        let raw = parse_hex_rgb(hex).unwrap_or(0xF75275);
                                        let swatch_rgba = rgb(raw);
                                        let check_ink = best_contrast_ink(swatch_rgba);
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "theme-preset-{name}"
                                            ))))
                                            .w(px(28.))
                                            .h(px(28.))
                                            .rounded_full()
                                            .p(px(2.))
                                            .border_1()
                                            .border_color(if selected {
                                                p.ink_1
                                            } else {
                                                p.line_strong
                                            })
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .hover(|s| s.opacity(0.9))
                                            .active(|s| s.opacity(0.76))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, _, window, cx| {
                                                    window.prevent_default();
                                                    cx.stop_propagation();
                                                    this.select_theme_preset(hex, window, cx);
                                                }),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .h_full()
                                                    .rounded_full()
                                                    .bg(swatch_rgba)
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .when(selected, |d| {
                                                        d.child(
                                                            svg()
                                                                .path("icons/check.svg")
                                                                .size(px(11.5))
                                                                .text_color(check_ink),
                                                        )
                                                    }),
                                            )
                                    })),
                            ),
                    )
                    .child(div().w_full().h(px(1.)).bg(p.line))
                    // Hex RGB input
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(editor_label(p, "Custom hex"))
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .font_family(crate::config::CODE_FONT)
                                            .text_color(p.ink_3)
                                            .child(draft_hex.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id("theme-draft-swatch")
                                            .w(px(28.))
                                            .h(px(28.))
                                            .flex_shrink_0()
                                            .rounded(rad)
                                            .bg(draft_rgba)
                                            .border_1()
                                            .border_color(p.line_strong),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .rounded(rad)
                                            .border_1()
                                            .border_color(if has_error {
                                                p.diff_del_fg
                                            } else {
                                                p.line_strong
                                            })
                                            .bg(p.bg_0)
                                            .child(if interactive {
                                                Input::new(&self.theme_studio.hex_input)
                                                    .into_any_element()
                                            } else {
                                                div()
                                                    .h(px(30.))
                                                    .px_2p5()
                                                    .flex()
                                                    .items_center()
                                                    .text_size(px(12.))
                                                    .font_family(crate::config::CODE_FONT)
                                                    .text_color(p.ink_1)
                                                    .truncate()
                                                    .child(draft_hex.clone())
                                                    .into_any_element()
                                            }),
                                    ),
                            )
                            .when_some(studio.input_error, |d, err| {
                                d.child(
                                    div()
                                        .id("theme-hex-error")
                                        .px_2()
                                        .py_1()
                                        .rounded(crate::ui::palette::corner(5.))
                                        .bg(p.diff_del_bg)
                                        .text_size(px(11.))
                                        .line_height(px(15.5))
                                        .text_color(p.diff_del_fg)
                                        .child(err.message()),
                                )
                            }),
                    )
                    // RGB sliders & steppers
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(editor_label(p, "RGB channels"))
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(p.ink_3)
                                            .child("Click/drag or +/-8"),
                                    ),
                            )
                            .children(RgbChannel::ALL.into_iter().map(|ch| {
                                self.render_rgb_slider_row(p, ch, draft_rgb.channel(ch), cx)
                            })),
                    )
                    .child(div().w_full().h(px(1.)).bg(p.line))
                    // Apply & Revert actions
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(
                                div()
                                    .id("theme-apply-btn")
                                    .w_full()
                                    .h(px(32.))
                                    .rounded(rad)
                                    .bg(if can_apply { p.ink_1 } else { p.bg_2 })
                                    .border_1()
                                    .border_color(if can_apply { p.ink_1 } else { p.line })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap_1p5()
                                    .when(can_apply, |d| {
                                        d.cursor_pointer()
                                            .hover(|s| s.opacity(0.9))
                                            .active(|s| s.opacity(0.78))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _, window, cx| {
                                                    window.prevent_default();
                                                    cx.stop_propagation();
                                                    this.apply_theme_studio(window, cx);
                                                }),
                                            )
                                    })
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .font_medium()
                                            .text_color(if can_apply { p.bg_0 } else { p.ink_3 })
                                            .child(if can_apply {
                                                "Apply"
                                            } else if has_error {
                                                "Fix hex to apply"
                                            } else {
                                                "Applied"
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .id("theme-revert-btn")
                                    .w_full()
                                    .h(px(28.))
                                    .rounded(rad)
                                    .bg(p.bg_0)
                                    .border_1()
                                    .border_color(if is_dirty { p.line_strong } else { p.line })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap_1p5()
                                    .when(is_dirty, |d| {
                                        d.cursor_pointer()
                                            .hover(move |s| s.bg(hover_bg))
                                            .active(|s| s.opacity(0.78))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _, window, cx| {
                                                    window.prevent_default();
                                                    cx.stop_propagation();
                                                    this.revert_theme_studio(window, cx);
                                                }),
                                            )
                                    })
                                    .child(
                                        svg()
                                            .path("icons/revert.svg")
                                            .size(px(12.))
                                            .text_color(if is_dirty { p.ink_2 } else { p.ink_3 }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(if is_dirty { p.ink_1 } else { p.ink_3 })
                                            .child("Revert to current"),
                                    ),
                            ),
                    ),
            )
    }

    fn render_rgb_slider_row(
        &self,
        p: &OledPalette,
        ch: RgbChannel,
        value: u8,
        cx: &mut Context<Self>,
    ) -> Div {
        let hover_bg = p.hover;
        let fill_color = match ch {
            RgbChannel::Red => rgb(0xEF4444),
            RgbChannel::Green => rgb(0x10B981),
            RgbChannel::Blue => rgb(0x3B82F6),
        };
        let fill_pct = (value as f32 / 255.0).clamp(0.0, 1.0);
        let ch_id = ch.name().to_lowercase();
        let is_dragging_this = self
            .theme_studio
            .state
            .active_rgb_drag
            .is_some_and(|drag| drag.channel == ch);
        let track_bounds = self.theme_studio.rgb_track_bounds.clone();

        div()
            .flex()
            .items_center()
            .gap_1()
            .child(
                div()
                    .w(px(12.))
                    .text_size(px(11.))
                    .font_semibold()
                    .text_color(p.ink_2)
                    .child(ch.short_label()),
            )
            // Minus stepper
            .child(
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "theme-rgb-{ch_id}-dec"
                    ))))
                    .w(px(20.))
                    .h(px(20.))
                    .flex_shrink_0()
                    .rounded(crate::ui::palette::corner(4.))
                    .bg(p.bg_0)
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
                        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            let delta = if ev.modifiers.shift { -1 } else { -8 };
                            this.step_theme_rgb_channel(ch, delta, window, cx);
                        }),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_medium()
                            .text_color(p.ink_2)
                            .child("-"),
                    ),
            )
            // Interactive slider bar (click or drag linearly across 0..=255 using laid-out bounds)
            .child(
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "theme-rgb-{ch_id}-track"
                    ))))
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h(px(18.))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.begin_theme_rgb_drag(ch, ev.position.x.into(), window, cx);
                        }),
                    )
                    // Background track + filled bar
                    .child(
                        div()
                            .w_full()
                            .h(px(6.))
                            .rounded_full()
                            .bg(p.bg_0)
                            .border_1()
                            .border_color(if is_dragging_this {
                                p.ink_1
                            } else {
                                p.line_strong
                            })
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .w(gpui_kit::relative(fill_pct))
                                    .bg(fill_color),
                            ),
                    )
                    // Record laid-out track bounds each frame for linear 0..=255 mapping
                    .child(
                        canvas(
                            move |bounds, _window, _cx| {
                                let mut arr = track_bounds.get();
                                arr[ch.index()] = Some(RgbTrackBounds {
                                    left_px: bounds.origin.x.into(),
                                    width_px: bounds.size.width.into(),
                                });
                                track_bounds.set(arr);
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0()
                        .size_full(),
                    ),
            )
            // Plus stepper
            .child(
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "theme-rgb-{ch_id}-inc"
                    ))))
                    .w(px(20.))
                    .h(px(20.))
                    .flex_shrink_0()
                    .rounded(crate::ui::palette::corner(4.))
                    .bg(p.bg_0)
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
                        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            let delta = if ev.modifiers.shift { 1 } else { 8 };
                            this.step_theme_rgb_channel(ch, delta, window, cx);
                        }),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_medium()
                            .text_color(p.ink_2)
                            .child("+"),
                    ),
            )
            // Numeric value readout
            .child(
                div()
                    .w(px(26.))
                    .flex_shrink_0()
                    .text_right()
                    .font_family(crate::config::CODE_FONT)
                    .text_size(px(11.))
                    .text_color(p.ink_2)
                    .child(format!("{value:3}")),
            )
    }

    fn render_theme_comparison_pane(
        &self,
        p: &OledPalette,
        wide_grid: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let studio = &self.theme_studio.state;
        let mut reports = studio.all_surface_reports().to_vec();
        reports.extend(studio.own_color.map(|c| studio.contrast_report(Surface::Custom(c))));
        let active_theme = self.config.appearance.surface();
        let draft_theme = studio.draft_theme;
        let draft_hex = studio.draft_accent_hex();

        let cards_container = if wide_grid {
            div()
                .w_full()
                .grid()
                .grid_cols(2)
                .gap_3()
                .children(reports.into_iter().map(|report| {
                    let is_selected = report.theme == draft_theme;
                    let is_active = report.theme == active_theme;
                    self.render_surface_panel(&report, is_selected, is_active, cx)
                }))
        } else {
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_2p5()
                .children(reports.into_iter().map(|report| {
                    let is_selected = report.theme == draft_theme;
                    let is_active = report.theme == active_theme;
                    self.render_surface_panel(&report, is_selected, is_active, cx)
                }))
        };

        div()
            .id("theme-comparison-pane")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .bg(p.bg_0)
            .overflow_y_scrollbar()
            .child(
                div()
                    .w_full()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    // Header bar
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
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(px(13.5))
                                            .font_semibold()
                                            .text_color(p.ink_1)
                                            .child("Live surface comparison"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(p.ink_3)
                                            .child(format!(
                                                "Click a surface to target it · Normal-text criterion {:.1}:1",
                                                WCAG_AA_NORMAL_TEXT
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .px_2()
                                    .py_1()
                                    .rounded(crate::ui::palette::corner(6.))
                                    .bg(p.bg_1)
                                    .border_1()
                                    .border_color(p.line)
                                    .child(
                                        div()
                                            .w(px(10.))
                                            .h(px(10.))
                                            .rounded_full()
                                            .bg(studio.last_valid_rgb.to_rgba())
                                            .border_1()
                                            .border_color(p.line_strong),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .font_medium()
                                            .text_color(p.ink_1)
                                            .child(format!(
                                                "Draft: {} · {}",
                                                draft_theme.label(),
                                                draft_hex
                                            )),
                                    ),
                            ),
                    )
                    .child(cards_container),
            )
    }

    fn render_surface_panel(
        &self,
        report: &SurfaceContrastReport,
        is_selected: bool,
        is_active: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let sp = &report.palette;
        let theme = report.theme;
        let rad = px(8.);
        let check_ink = best_contrast_ink(sp.signal);
        let btn_ink = best_contrast_ink(sp.signal);
        let selected_badge_bg = if is_selected { sp.ink_1 } else { sp.bg_2 };
        let selected_badge_fg = if is_selected { sp.bg_0 } else { sp.ink_3 };

        let notices = report.notices();

        div()
            .id(ElementId::Name(SharedString::from(format!(
                "theme-surface-{}",
                theme.label().to_lowercase()
            ))))
            .w_full()
            .min_w_0()
            .rounded(rad)
            .bg(sp.bg_0)
            .border_1()
            .border_color(if is_selected { sp.ink_1 } else { sp.line_strong })
            .overflow_hidden()
            .flex()
            .flex_col()
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.select_theme_surface(theme, cx);
                }),
            )
            // Surface header strip
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .px_3()
                    .py_2()
                    .bg(sp.bg_1)
                    .rounded_t(px(7.))
                    .border_b_1()
                    .border_color(sp.line)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .w(px(16.))
                                    .h(px(16.))
                                    .flex_shrink_0()
                                    .rounded_full()
                                    .bg(if is_selected { sp.signal } else { sp.bg_2 })
                                    .border_1()
                                    .border_color(if is_selected {
                                        sp.ink_1
                                    } else {
                                        sp.line_strong
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when(is_selected, |d| {
                                        d.child(
                                            svg()
                                                .path("icons/check.svg")
                                                .size(px(10.))
                                                .text_color(check_ink),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(12.5))
                                    .font_semibold()
                                    .text_color(sp.ink_1)
                                    .child(theme.label()),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(10.5))
                                    .font_family(crate::config::CODE_FONT)
                                    .text_color(sp.ink_3)
                                    .child(match theme {
                                        Surface::Custom(c) => format!("#{c:06X}"),
                                        Surface::Theme(_) => report.effective_accent_hex.clone(),
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .flex_shrink_0()
                            .when(is_active, |d| {
                                d.child(
                                    div()
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
                                        .px(px(5.5))
                                        .py(px(1.))
                                        .rounded(crate::ui::palette::corner(4.))
                                        .bg(sp.bg_2)
                                        .border_1()
                                        .border_color(sp.line)
                                        .text_size(px(10.))
                                        .text_color(sp.ink_2)
                                        .child("Active"),
                                )
                            })
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .px(px(6.))
                                    .py(px(1.))
                                    .rounded(crate::ui::palette::corner(4.))
                                    .bg(selected_badge_bg)
                                    .text_size(px(10.))
                                    .font_medium()
                                    .text_color(selected_badge_fg)
                                    .child(if is_selected { "Selected" } else { "Select" }),
                            ),
                    ),
            )
            // Deduplicated surface notices (e.g. Paper monochrome remap)
            .children(notices.into_iter().map(|notice| {
                div()
                    .w_full()
                    .px_3()
                    .py_1()
                    .bg(sp.bg_2)
                    .border_b_1()
                    .border_color(sp.line)
                    .text_size(px(10.5))
                    .text_color(sp.ink_2)
                    .child(notice)
            }))
            // Miniature real-world Mu UI specimen
            .child(
                div()
                    .w_full()
                    .px_3()
                    .py_2p5()
                    .flex()
                    .flex_col()
                    .gap_2()
                    // Specimen row 1: Selected pill + file/step metadata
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
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .px(px(7.))
                                            .py(px(2.))
                                            .rounded(crate::ui::palette::corner(5.))
                                            .bg(sp.signal_soft)
                                            .border_1()
                                            .border_color(sp.signal)
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .child(
                                                svg()
                                                    .path("icons/bolt.svg")
                                                    .size(px(10.))
                                                    .text_color(report.selected_label_ink),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .font_medium()
                                                    .text_color(report.selected_label_ink)
                                                    .child("Build"),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .font_family(crate::config::CODE_FONT)
                                            .text_color(sp.ink_3)
                                            .child("retry.rs"),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(sp.ink_3)
                                    .child("Step 2/4"),
                            ),
                    )
                    // Specimen row 2: Primary body text
                    .child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .text_color(sp.ink_1)
                            .child("Cap webhook retries at 3 attempts with backoff."),
                    )
                    // Specimen row 3: Raw accent link + accent action button
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_medium()
                                    .text_color(sp.signal)
                                    .child("Inspect retry diff"),
                            )
                            .child(
                                div()
                                    .px(px(8.))
                                    .py(px(3.))
                                    .rounded(crate::ui::palette::corner(5.))
                                    .bg(sp.signal)
                                    .border_1()
                                    .border_color(sp.line_strong)
                                    .text_size(px(11.))
                                    .font_medium()
                                    .text_color(btn_ink)
                                    .child("Approve"),
                            ),
                    ),
            )
            // WCAG numeric contrast readout
            .child(
                div()
                    .w_full()
                    .px_3()
                    .py_2()
                    .bg(sp.bg_1)
                    .rounded_b(px(7.))
                    .border_t_1()
                    .border_color(sp.line)
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .child(render_contrast_row(
                        sp,
                        "Accent text / base",
                        report.accent_on_base_ratio,
                        report.accent_on_base_passes,
                        None,
                    ))
                    .child(render_contrast_row(
                        sp,
                        "Selected pill / fill",
                        report.selected_label_ratio,
                        report.selected_label_passes,
                        Some(if report.selected_label_uses_accent {
                            "accent ink"
                        } else {
                            "auto ink"
                        }),
                    ))
                    .child(render_contrast_row(
                        sp,
                        "Primary text / base",
                        report.primary_text_ratio,
                        report.primary_text_passes,
                        None,
                    )),
            )
            .into_any_element()
    }
}

fn editor_label(p: &OledPalette, text: &'static str) -> Div {
    div()
        .text_size(px(11.5))
        .font_semibold()
        .text_color(p.ink_1)
        .child(text)
}

fn render_contrast_row(
    sp: &OledPalette,
    label: &'static str,
    ratio: f32,
    passes: bool,
    note: Option<&'static str>,
) -> Div {
    let (pill_bg, pill_fg, status_word): (Rgba, Rgba, &'static str) = if passes {
        (sp.diff_add_bg, sp.diff_add_fg, "Pass")
    } else {
        (sp.diff_del_bg, sp.diff_del_fg, "Low")
    };

    div()
        .w_full()
        .min_w_0()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(11.))
                        .text_color(sp.ink_2)
                        .child(label),
                )
                .when_some(note, |d, n| {
                    d.child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_size(px(10.))
                            .text_color(sp.ink_3)
                            .child(format!("({n})")),
                    )
                }),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .flex_shrink_0()
                .child(
                    div()
                        .whitespace_nowrap()
                        .font_family(crate::config::CODE_FONT)
                        .text_size(px(11.))
                        .text_color(sp.ink_1)
                        .child(format!("{:.2}:1", (ratio * 100.0).floor() / 100.0)),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(px(5.))
                        .py(px(1.))
                        .rounded(crate::ui::palette::corner(4.))
                        .bg(pill_bg)
                        .text_size(px(10.))
                        .font_medium()
                        .text_color(pill_fg)
                        .child(status_word),
                ),
        )
}
