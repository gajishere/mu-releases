use std::time::Instant;

use gpui_kit::{
    AnyElement, Context, ElementId, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled, Window,
    component::{StyledExt as _, input::Input},
    deferred, div, prelude::FluentBuilder as _, px, rgba, svg,
};

use crate::PlaygroundApp;
use crate::accent_label_ink;
use crate::command_palette::{
    CommandIcon, PALETTE_LIST_PAD_Y_PX, PALETTE_ROW_GAP_PX, PALETTE_ROW_HEIGHT_PX,
    PaletteCommand, filter_commands,
};
use crate::ui::assets::provider_svg_path;
use crate::ui::palette::OledPalette;
use crate::ui::primitives::kbd_chip;

impl PlaygroundApp {
    pub(crate) fn palette_list_viewport_height(&self, window: &Window) -> f32 {
        let viewport_h: f32 = window.viewport_size().height.into();
        let top_offset = if viewport_h < 620.0 { 46.0 } else { 64.0 };
        (viewport_h - top_offset - 136.0).clamp(150.0, 340.0)
    }

    pub(crate) fn render_command_palette_overlay(
        &mut self,
        p: &OledPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let now = Instant::now();
        let reduced = self.state.motion_spec().is_reduced();
        let is_open = self.state.command_palette.open;
        let anim = self
            .motion_lab
            .sample_command_palette_visuals(is_open, now, reduced);
        if !anim.visible {
            self.motion_lab.clear_palette_close_snapshot();
            return None;
        }
        if anim.animating {
            self.request_paced_animation_frame(window, cx);
        }

        let (query, results, selected_idx) = if is_open {
            let query = self.state.command_palette.query.clone();
            let results = filter_commands(&self.state, &query);
            self.state.command_palette.sync_selection(&results);
            let selected_idx = self.state.command_palette.selected_index;
            (query, results, selected_idx)
        } else if let Some(snap) = self.motion_lab.palette_close_snapshot() {
            (snap.query.clone(), snap.results.clone(), snap.selected_index)
        } else {
            return None;
        };

        let viewport_w: f32 = window.viewport_size().width.into();
        let viewport_h: f32 = window.viewport_size().height.into();
        let panel_w = (viewport_w - 32.0).clamp(320.0, 520.0);
        let top_offset = if viewport_h < 620.0 { 46.0 } else { 64.0 };
        let anchored_top = (top_offset + anim.slide_y_px).max(0.0);
        let max_list_h = self.palette_list_viewport_height(window);

        let mut dim_bg = if p.is_light {
            rgba(0x16161838)
        } else {
            rgba(0x00000088)
        };
        dim_bg.a *= anim.backdrop_opacity_scale;

        let result_count_label = if query.trim().is_empty() {
            format!("{} commands", results.len())
        } else if results.len() == 1 {
            "1 match".into()
        } else {
            format!("{} matches", results.len())
        };

        let list_body: AnyElement = if results.is_empty() {
            let trimmed = query.trim();
            div()
                .id("command-palette-empty")
                .w_full()
                .px_4()
                .py(px(28.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_1p5()
                .child(
                    svg()
                        .path("icons/search.svg")
                        .size(px(16.))
                        .text_color(p.ink_3),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_medium()
                        .text_color(p.ink_1)
                        .child(format!("No commands matching \"{trimmed}\"")),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(p.ink_3)
                        .child("Try a tab name, model like GPT-6.3 Astra, surface theme, or Esc to close."),
                )
                .into_any_element()
        } else {
            let hover_bg = p.hover;
            let selected_ink = accent_label_ink(p);
            let rows: Vec<AnyElement> = results
                .iter()
                .enumerate()
                .map(|(idx, cmd)| {
                    self.render_palette_row(
                        idx,
                        cmd,
                        idx == selected_idx,
                        anim.interactive,
                        p,
                        hover_bg,
                        selected_ink,
                        cx,
                    )
                })
                .collect();

            div()
                .id("command-palette-list")
                .w_full()
                .max_h(px(max_list_h))
                .overflow_y_scroll()
                .track_scroll(&self.palette_scroll_handle)
                .child(
                    div()
                        .w_full()
                        .flex_none()
                        .px_1p5()
                        .py(px(PALETTE_LIST_PAD_Y_PX))
                        .flex()
                        .flex_col()
                        .gap(px(PALETTE_ROW_GAP_PX))
                        .children(rows),
                )
                .into_any_element()
        };

        let search_slot: AnyElement = if anim.interactive {
            Input::new(&self.palette_search_input)
                .appearance(false)
                .into_any_element()
        } else {
            div()
                .h(px(22.))
                .flex()
                .items_center()
                .text_size(px(13.))
                .text_color(if query.is_empty() { p.ink_3 } else { p.ink_1 })
                .truncate()
                .child(if query.is_empty() {
                    "Jump to tab, switch model, or run action…".to_string()
                } else {
                    query.clone()
                })
                .into_any_element()
        };

        let overlay = div()
            .id("command-palette-backdrop")
            .absolute()
            .inset_0()
            .bg(dim_bg)
            .flex()
            .items_start()
            .justify_center()
            .pt(px(anchored_top))
            .when(anim.interactive, |d| {
                d.occlude().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.dismiss_command_palette(window, cx);
                    }),
                )
            })
            .child(
                div()
                    .id("command-palette-panel")
                    .w(px(panel_w))
                    .rounded(px(10.))
                    .bg(p.bg_1)
                    .border_1()
                    .border_color(p.line_strong)
                    .opacity(anim.opacity)
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .when(anim.interactive, |d| {
                        d.on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                    })
                    // Search header
                    .child(
                        div()
                            .id("command-palette-header")
                            .w_full()
                            .px_3()
                            .py_2()
                            .bg(p.bg_1)
                            .border_b_1()
                            .border_color(p.line)
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                svg()
                                    .path("icons/search.svg")
                                    .size(px(14.))
                                    .text_color(p.ink_2)
                                    .flex_shrink_0(),
                            )
                            .child(div().flex_1().min_w_0().child(search_slot))
                            .child(kbd_chip(p, "Esc")),
                    )
                    // Results list or empty state
                    .child(list_body)
                    // Compact keyboard footer
                    .child(
                        div()
                            .id("command-palette-footer")
                            .w_full()
                            .px_3()
                            .py_1p5()
                            .bg(p.bg_0)
                            .border_t_1()
                            .border_color(p.line)
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2p5()
                                    .child(footer_hint(p, "Up/Down", "Select"))
                                    .child(footer_hint(p, "Enter", "Run"))
                                    .child(footer_hint(p, "Esc", "Close")),
                            )
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(p.ink_3)
                                    .flex_shrink_0()
                                    .child(result_count_label),
                            ),
                    ),
            );

        Some(deferred(overlay).with_priority(10).into_any_element())
    }

    #[allow(clippy::too_many_arguments)]
    fn render_palette_row(
        &self,
        idx: usize,
        cmd: &PaletteCommand,
        is_selected: bool,
        interactive: bool,
        p: &OledPalette,
        hover_bg: gpui_kit::Rgba,
        selected_ink: gpui_kit::Rgba,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let action = cmd.action.clone();
        let row_bg = if is_selected { p.signal_soft } else { p.bg_1 };
        let row_border = if is_selected {
            p.signal
        } else {
            rgba(0x00000000)
        };
        let (icon_path, icon_color) = match cmd.icon {
            CommandIcon::Tab => ("icons/chevron-right.svg", if is_selected { p.ink_1 } else { p.ink_3 }),
            CommandIcon::Provider(provider) => (provider_svg_path(provider), p.provider_color(provider)),
            CommandIcon::Palette => ("icons/palette.svg", if is_selected { p.ink_1 } else { p.ink_2 }),
            CommandIcon::Motion => ("icons/bolt.svg", if is_selected { p.ink_1 } else { p.ink_2 }),
            CommandIcon::Action => ("icons/play.svg", if is_selected { p.ink_1 } else { p.ink_2 }),
            CommandIcon::Layout => ("icons/sidebar.svg", if is_selected { p.ink_1 } else { p.ink_2 }),
        };

        div()
            .id(ElementId::Name(SharedString::from(format!(
                "palette-row-{idx}-{}",
                cmd.id
            ))))
            .w_full()
            .h(px(PALETTE_ROW_HEIGHT_PX))
            .px_2p5()
            .rounded(px(6.))
            .bg(row_bg)
            .border_1()
            .border_color(row_border)
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .when(interactive, |d| {
                d.cursor_pointer()
                    .when(!is_selected, |s| s.hover(move |h| h.bg(hover_bg)))
                    .active(|s| s.opacity(0.84))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.execute_palette_action(action.clone(), window, cx);
                        }),
                    )
            })
            // Leading icon + primary title + optional subtitle + Current marker
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        svg()
                            .path(icon_path)
                            .size(px(13.))
                            .text_color(icon_color)
                            .flex_shrink_0(),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .when(is_selected, |d| d.font_medium())
                            .text_color(p.ink_1)
                            .truncate()
                            .child(cmd.title.clone()),
                    )
                    .when_some(cmd.subtitle.clone(), |d, sub| {
                        d.child(
                            div()
                                .text_size(px(11.))
                                .text_color(if is_selected { p.ink_2 } else { p.ink_3 })
                                .truncate()
                                .child(sub),
                        )
                    })
                    .when(cmd.is_current, |d| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .px(px(5.))
                                .py(px(1.))
                                .rounded(px(4.))
                                .bg(if is_selected { p.bg_2 } else { p.signal_soft })
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    svg()
                                        .path("icons/check.svg")
                                        .size(px(9.5))
                                        .text_color(selected_ink),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .font_medium()
                                        .text_color(selected_ink)
                                        .child("Current"),
                                ),
                        )
                    }),
            )
            // Trailing shortcut hint + restrained category label
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .when_some(cmd.shortcut, |d, sc| d.child(kbd_chip(p, sc)))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(if is_selected { p.ink_2 } else { p.ink_3 })
                            .child(cmd.category_tag),
                    ),
            )
            .into_any_element()
    }
}

fn footer_hint(p: &OledPalette, key: &str, label: &str) -> gpui_kit::Div {
    div()
        .flex()
        .items_center()
        .gap_1()
        .child(kbd_chip(p, key))
        .child(
            div()
                .text_size(px(10.5))
                .text_color(p.ink_3)
                .child(label.to_string()),
        )
}
