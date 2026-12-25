use gpui_kit::{
    AnyElement, Context, Div, ElementId, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Rgba, SharedString,
    StatefulInteractiveElement as _, Styled, Window, canvas,
    component::{StyledExt as _, input::Input, scroll::ScrollableElement as _},
    div, prelude::FluentBuilder as _, px, rgb, svg,
};

use crate::PlaygroundApp;
use crate::accent_label_ink;
use crate::theme_studio::{
    RgbChannel, RgbTrackBounds, SurfaceContrastReport, WCAG_AA_NORMAL_TEXT, best_contrast_ink,
    format_appearance_toml_snippet,
};
use crate::ui::palette::{ACCENT_PRESETS, OledPalette, parse_hex_rgb};

impl PlaygroundApp {
    pub(crate) fn render_theme_stage(
        &self,
        p: &OledPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let viewport_w: f32 = window.viewport_size().width.into();
        let wide_grid = viewport_w >= 960.0;
        let editor_w = if wide_grid { 292.0 } else { 264.0 };
        let is_dragging = self.state.theme_studio.active_rgb_drag.is_some();

        div()
            .id("theme-studio-root")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .w_full()
            .bg(p.bg_0)
            .flex()
            .when(is_dragging, |d| d.cursor_ew_resize())
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                if this.state.theme_studio.active_rgb_drag.is_none() {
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
            .child(self.render_theme_editor_pane(p, editor_w, wide_grid, cx))
            .child(self.render_theme_comparison_pane(p, wide_grid, cx))
            .into_any_element()
    }

    fn render_theme_editor_pane(
        &self,
        p: &OledPalette,
        width_px: f32,
        wide_grid: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let studio = &self.state.theme_studio;
        let active = &self.state.appearance;
        let rad = px(6.);
        let hover_bg = p.hover;
        let draft_rgb = studio.last_valid_rgb;
        let draft_hex = studio.draft_accent_hex();
        let draft_rgba = draft_rgb.to_rgba();
        let can_apply = studio.can_apply(active);
        let is_dirty = studio.is_dirty(active);
        let can_copy = studio.can_copy();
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
            (p.signal_soft, accent_label_ink(p))
        } else {
            (p.bg_2, p.ink_2)
        };

        let toml_preview = studio
            .toml_snippet()
            .unwrap_or_else(|| format_appearance_toml_snippet(studio.draft_theme, &draft_hex));
        let editor_pad = if wide_grid { px(12.) } else { px(10.) };
        let editor_gap = if wide_grid { px(12.) } else { px(8.5) };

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
                    // Header row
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
                                        svg()
                                            .path("icons/palette.svg")
                                            .size(px(13.5))
                                            .text_color(p.ink_2),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .font_semibold()
                                            .text_color(p.ink_1)
                                            .child("Theme Studio"),
                                    ),
                            )
                            .child(
                                div()
                                    .px(px(6.))
                                    .py(px(1.5))
                                    .rounded(px(4.))
                                    .bg(status_bg)
                                    .text_size(px(10.5))
                                    .font_medium()
                                    .text_color(status_fg)
                                    .child(status_text),
                            ),
                    )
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
                                            .font_family("JetBrains Mono")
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
                                            .child(Input::new(&self.theme_hex_input)),
                                    ),
                            )
                            .when_some(studio.input_error, |d, err| {
                                d.child(
                                    div()
                                        .id("theme-hex-error")
                                        .px_2()
                                        .py_1()
                                        .rounded(px(5.))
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
                                    .h(px(30.))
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
                                                "Apply to playground"
                                            } else if has_error {
                                                "Fix hex to apply"
                                            } else {
                                                "Applied to playground"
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
                    )
                    .child(div().w_full().h(px(1.)).bg(p.line))
                    // Copy settings for [appearance]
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
                                    .gap_1()
                                    .child(editor_label(p, "Settings snippet"))
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .font_family("JetBrains Mono")
                                            .text_color(p.ink_3)
                                            .child("[appearance]"),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .px_2()
                                    .py_1p5()
                                    .rounded(rad)
                                    .bg(p.bg_0)
                                    .border_1()
                                    .border_color(p.line)
                                    .font_family("JetBrains Mono")
                                    .text_size(px(11.))
                                    .line_height(px(16.5))
                                    .text_color(if can_copy { p.ink_2 } else { p.ink_3 })
                                    .child(toml_preview),
                            )
                            .child(
                                div()
                                    .id("theme-copy-settings-btn")
                                    .w_full()
                                    .h(px(28.))
                                    .rounded(rad)
                                    .bg(if can_copy { p.bg_2 } else { p.bg_0 })
                                    .border_1()
                                    .border_color(if can_copy { p.line_strong } else { p.line })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap_1p5()
                                    .when(can_copy, |d| {
                                        d.cursor_pointer()
                                            .hover(move |s| s.bg(hover_bg))
                                            .active(|s| s.opacity(0.78))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _, window, cx| {
                                                    window.prevent_default();
                                                    this.copy_theme_settings(cx);
                                                }),
                                            )
                                    })
                                    .child(
                                        svg()
                                            .path(if studio.copied_feedback_active {
                                                "icons/check.svg"
                                            } else {
                                                "icons/copy.svg"
                                            })
                                            .size(px(12.))
                                            .text_color(if !can_copy {
                                                p.ink_3
                                            } else if studio.copied_feedback_active {
                                                p.diff_add_fg
                                            } else {
                                                p.ink_2
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .font_medium()
                                            .text_color(if !can_copy {
                                                p.ink_3
                                            } else if studio.copied_feedback_active {
                                                p.diff_add_fg
                                            } else {
                                                p.ink_1
                                            })
                                            .child(if studio.copied_feedback_active {
                                                "Copied for [appearance]"
                                            } else {
                                                "Copy settings"
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .line_height(px(14.5))
                                    .text_color(p.ink_3)
                                    .child("Copies 2 TOML lines for [appearance] in config.toml. Local preview only — nothing is saved to disk."),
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
            .state
            .theme_studio
            .active_rgb_drag
            .is_some_and(|drag| drag.channel == ch);
        let track_bounds = self.theme_rgb_track_bounds.clone();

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
                    .rounded(px(4.))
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
                    .rounded(px(4.))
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
                    .font_family("JetBrains Mono")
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
        let studio = &self.state.theme_studio;
        let reports = studio.all_surface_reports();
        let active_theme = self.state.appearance.theme;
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
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2p5()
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
                                    .rounded(px(6.))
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

        div()
            .id(ElementId::Name(SharedString::from(format!(
                "theme-surface-{}",
                theme.label().to_lowercase()
            ))))
            .w_full()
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
                    this.select_theme_surface(theme, cx);
                }),
            )
            // Surface header strip
            .child(
                div()
                    .w_full()
                    .px_3()
                    .py_2()
                    .bg(sp.bg_1)
                    .border_b_1()
                    .border_color(sp.line)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .min_w_0()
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
                                    .text_size(px(12.5))
                                    .font_semibold()
                                    .text_color(sp.ink_1)
                                    .child(theme.label()),
                            )
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .font_family("JetBrains Mono")
                                    .text_color(sp.ink_3)
                                    .child(report.effective_accent_hex.clone()),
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
                                        .px(px(5.5))
                                        .py(px(1.))
                                        .rounded(px(4.))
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
                                    .px(px(6.))
                                    .py(px(1.))
                                    .rounded(px(4.))
                                    .bg(selected_badge_bg)
                                    .text_size(px(10.))
                                    .font_medium()
                                    .text_color(selected_badge_fg)
                                    .child(if is_selected { "Selected" } else { "Select" }),
                            ),
                    ),
            )
            // Paper monochrome remap notice when active
            .when(report.paper_monochrome_remapped, |d| {
                d.child(
                    div()
                        .w_full()
                        .px_3()
                        .py_1()
                        .bg(sp.bg_2)
                        .border_b_1()
                        .border_color(sp.line)
                        .text_size(px(10.5))
                        .text_color(sp.ink_2)
                        .child("Monochrome #F3F2EE remaps to #18181B on Paper for legibility."),
                )
            })
            // Miniature real-world Mu UI specimen (same webhook retry step on every surface)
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
                                        // Real selected pill using signal_soft + signal border + accent_label_ink
                                        div()
                                            .px(px(7.))
                                            .py(px(2.))
                                            .rounded(px(5.))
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
                                            .font_family("JetBrains Mono")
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
                                    .rounded(px(5.))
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
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .min_w_0()
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(sp.ink_2)
                        .child(label),
                )
                .when_some(note, |d, n| {
                    d.child(
                        div()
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
                        .font_family("JetBrains Mono")
                        .text_size(px(11.))
                        .text_color(sp.ink_1)
                        .child(format!("{ratio:.2}:1")),
                )
                .child(
                    div()
                        .px(px(5.))
                        .py(px(1.))
                        .rounded(px(4.))
                        .bg(pill_bg)
                        .text_size(px(10.))
                        .font_medium()
                        .text_color(pill_fg)
                        .child(status_word),
                ),
        )
}
