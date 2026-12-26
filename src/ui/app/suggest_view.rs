use gpui_kit::{
    AnyElement, Context, ElementId, Focusable as _, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, Rgba, SharedString, StatefulInteractiveElement as _, Styled,
    Window, component::StyledExt as _, deferred, div, point, prelude::FluentBuilder as _,
    px, rgba, svg,
};

use super::MuApp;
use crate::model::SessionMode;
use crate::ui::palette::OledPalette;
use crate::ui::primitives::{ButtonVariant, action_button, kbd_chip};
use crate::ui::slash_commands::{SlashCommandId, build_slash_catalog};
use crate::ui::suggestions::{
    AcceptanceMode, AcceptanceSideEffect, SUGGESTION_LIST_PAD_Y_PX, SUGGESTION_MAX_LIST_H_PX,
    SUGGESTION_ROW_GAP_PX, SUGGESTION_ROW_HEIGHT_PX, SuggestionItem, apply_suggestion_acceptance,
    composer_draft_with_trigger, compute_suggestion_scroll_y, is_slash_trigger_applicable,
};

/// Frozen suggestions popover view kept rendered during a Fluid exit transition.
#[derive(Debug, Clone)]
pub(super) struct SuggestionsCloseSnapshot {
    pub(super) trigger: char,
    pub(super) query: String,
    pub(super) has_folder: bool,
    pub(super) items: Vec<SuggestionItem>,
    pub(super) selected_idx: usize,
}

impl MuApp {
    pub(super) fn has_workspace_folder(&self) -> bool {
        self.workspace_file_cache.has_folder
    }

    pub(super) fn ensure_slash_catalog(&mut self) {
        if self.slash_catalog_dirty {
            let skills = self.all_universal_skills();
            self.cached_slash_catalog = build_slash_catalog(&skills);
            self.slash_catalog_dirty = false;
        }
    }

    fn read_composer_cursor_sig(&self, cx: &Context<Self>) -> (usize, usize, bool) {
        let input = self.composer_input.read(cx);
        let text_len = input.text().len();
        let selection = input.selected_range();
        let caret = input.cursor().min(text_len);
        (caret, text_len, selection.is_empty())
    }

    pub(super) fn read_composer_snapshot(&self, cx: &Context<Self>) -> (SharedString, usize, bool) {
        let input = self.composer_input.read(cx);
        let text = input.value();
        let selection = input.selected_range();
        let mut caret = input.cursor().min(text.len());
        while caret > 0 && !text.is_char_boundary(caret) {
            caret -= 1;
        }
        (text, caret, selection.is_empty())
    }

    pub(super) fn suggestions_blocked_by_overlay(&self) -> bool {
        self.palette_open
            || self.settings_open
            || self.new_session_modal_open
            || self.review.is_open()
            || self.selected_node_id.is_some()
    }

    /// Reconciles suggestion visibility in one place: closes the popover whenever the composer
    /// does not have focus or any modal/overlay is open, and ensures the cached slash catalog is
    /// fresh whenever a `/` popover is open.
    pub(super) fn reconcile_suggestions_visibility(
        &mut self,
        window: &Window,
        cx: &Context<Self>,
    ) {
        if !self.suggestions.is_open() {
            return;
        }
        let composer_focused = self.composer_input.read(cx).focus_handle(cx).is_focused(window);
        if !composer_focused || self.suggestions_blocked_by_overlay() {
            self.clear_suggestions();
            return;
        }
        if let Some(trigger) = self.suggestions.active_token.as_ref().map(|t| t.trigger) {
            match trigger {
                '/' => self.ensure_slash_catalog(),
                '@' => {
                    let has_folder = self.has_workspace_folder();
                    self.suggestions.ensure_mention_cache(
                        &self.workspace_file_cache.files,
                        self.workspace_file_cache.generation,
                        has_folder,
                    );
                }
                _ => {}
            }
        }
    }

    pub(super) fn sync_suggestions_on_edit(&mut self, cx: &mut Context<Self>) {
        if self.suggestions_blocked_by_overlay() {
            self.clear_suggestions();
            return;
        }
        let (text, caret, sel_empty) = self.read_composer_snapshot(cx);
        self.last_cursor_sync = Some((caret, text.len(), sel_empty));
        let has_folder = self.has_workspace_folder();
        let needs_slash = text.trim_start().starts_with('/');
        if needs_slash {
            self.ensure_slash_catalog();
        }
        let commands = if needs_slash {
            self.cached_slash_catalog.as_slice()
        } else {
            &[]
        };
        let prev_token = self.suggestions.active_token.clone();
        let opened = self.suggestions.sync_on_edit(
            &text,
            caret,
            sel_empty,
            &self.workspace_file_cache.files,
            self.workspace_file_cache.generation,
            has_folder,
            commands,
        );
        if opened {
            // Overlay exclusivity: close node/model popover when suggestions open.
            self.selected_node_id = None;
            if prev_token != self.suggestions.active_token {
                self.suggestions_scroll_handle
                    .set_offset(point(px(0.), px(0.)));
            }
        }
    }

    pub(super) fn sync_suggestions_on_cursor(&mut self, cx: &mut Context<Self>) -> bool {
        if self.suggestions_blocked_by_overlay() {
            return self.clear_suggestions();
        }
        // Check caret signature via borrowed Rope length before materializing the full draft text.
        let sig = self.read_composer_cursor_sig(cx);
        if self.last_cursor_sync == Some(sig) {
            return false;
        }
        self.last_cursor_sync = Some(sig);
        if !self.suggestions.is_open() && !self.suggestions.has_suppressed() {
            return false;
        }

        let (text, caret, sel_empty) = self.read_composer_snapshot(cx);
        self.last_cursor_sync = Some((caret, text.len(), sel_empty));

        let has_folder = self.has_workspace_folder();
        let needs_slash = self
            .suggestions
            .active_token
            .as_ref()
            .is_some_and(|t| t.trigger == '/');
        if needs_slash {
            self.ensure_slash_catalog();
        }
        let commands = if needs_slash {
            self.cached_slash_catalog.as_slice()
        } else {
            &[]
        };
        let changed = self.suggestions.sync_on_cursor_or_selection(
            &text,
            caret,
            sel_empty,
            &self.workspace_file_cache.files,
            self.workspace_file_cache.generation,
            has_folder,
            commands,
        );
        if changed && self.suggestions.is_open() {
            self.suggestions_scroll_handle
                .set_offset(point(px(0.), px(0.)));
        }
        changed
    }

    pub(super) fn clear_suggestions(&mut self) -> bool {
        if self.suggestions.clear() {
            self.suggestions_scroll_handle
                .set_offset(point(px(0.), px(0.)));
            true
        } else {
            false
        }
    }

    pub(super) fn can_trigger_slash_popover(&self, cx: &Context<Self>) -> bool {
        is_slash_trigger_applicable(self.composer_input.read(cx).text().chars())
    }

    pub(super) fn trigger_composer_popover(
        &mut self,
        trigger: char,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if trigger == '/' && !self.can_trigger_slash_popover(cx) {
            return;
        }
        let current = self.composer_input.read(cx).value().to_string();
        let Some((next_text, next_caret)) = composer_draft_with_trigger(&current, trigger) else {
            return;
        };
        let changed = next_text != current;
        self.prompt_history = None;
        self.pending_unknown_slash_draft = None;
        if trigger == '@' {
            self.ensure_workspace_files_indexed(cx);
        }
        self.composer_input.update(cx, |input, cx| {
            if changed {
                input.replace_all(next_text, window, cx);
            }
            input.set_selected_range(next_caret..next_caret, cx);
            input.focus(window, cx);
        });
        // Clear any prior dismissal snapshot so clicking the hint reliably opens the popover.
        self.clear_suggestions();
        self.sync_suggestions_on_edit(cx);
        cx.notify();
    }

    pub(super) fn dismiss_suggestions(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let (text, caret, _) = self.read_composer_snapshot(cx);
        if self.suggestions.dismiss(&text, caret) {
            self.suggestions_scroll_handle
                .set_offset(point(px(0.), px(0.)));
            if !self.suggestions_blocked_by_overlay() {
                self.composer_input
                    .update(cx, |input, cx| input.focus(window, cx));
            }
            cx.notify();
            true
        } else {
            false
        }
    }

    pub(super) fn move_suggestion_selection(&mut self, delta: i32, cx: &mut Context<Self>) {
        let has_folder = self.has_workspace_folder();
        let needs_slash = self
            .suggestions
            .active_token
            .as_ref()
            .is_some_and(|t| t.trigger == '/');
        if needs_slash {
            self.ensure_slash_catalog();
        }
        let commands = if needs_slash {
            self.cached_slash_catalog.as_slice()
        } else {
            &[]
        };
        if let Some((next_idx, count)) = self.suggestions.move_selection(
            delta,
            &self.workspace_file_cache.files,
            self.workspace_file_cache.generation,
            has_folder,
            commands,
        ) {
            let current_y: f32 = self.suggestions_scroll_handle.offset().y.into();
            let next_y = compute_suggestion_scroll_y(
                next_idx,
                count,
                current_y,
                SUGGESTION_MAX_LIST_H_PX,
            );
            self.suggestions_scroll_handle
                .set_offset(point(px(0.), px(next_y)));
            cx.notify();
        }
    }

    pub(super) fn accept_selected_suggestion(
        &mut self,
        mode: AcceptanceMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let has_folder = self.has_workspace_folder();
        let needs_slash = self
            .suggestions
            .active_token
            .as_ref()
            .is_some_and(|t| t.trigger == '/');
        if needs_slash {
            self.ensure_slash_catalog();
        }
        let commands = if needs_slash {
            self.cached_slash_catalog.as_slice()
        } else {
            &[]
        };
        let Some(item) = self.suggestions.selected_item(
            &self.workspace_file_cache.files,
            self.workspace_file_cache.generation,
            has_folder,
            commands,
        ) else {
            // With zero matches (or no folder), Enter/Tab dismisses and does not send.
            self.dismiss_suggestions(window, cx);
            return;
        };
        self.accept_suggestion_item(item, mode, window, cx);
    }

    pub(super) fn accept_suggestion_item(
        &mut self,
        item: SuggestionItem,
        mode: AcceptanceMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(token) = self.suggestions.active_token.clone() else {
            return;
        };
        let (text, _, _) = self.read_composer_snapshot(cx);
        let Some(outcome) = apply_suggestion_acceptance(&text, &token, &item, mode) else {
            self.dismiss_suggestions(window, cx);
            return;
        };

        // If `/review` is triggered while a run is active, leave the token in place and show a status notice.
        if outcome.side_effect == AcceptanceSideEffect::RunCommand(SlashCommandId::Review)
            && self.is_running()
        {
            self.dismiss_suggestions(window, cx);
            self.status_notice =
                Some("Wait for the active run to finish before running /review.".into());
            cx.notify();
            return;
        }

        self.suggestions
            .mark_accepted(&outcome.new_text, outcome.new_caret);
        self.suggestions_scroll_handle
            .set_offset(point(px(0.), px(0.)));

        let new_text = outcome.new_text.clone();
        let mut new_caret = outcome.new_caret.min(new_text.len());
        while new_caret > 0 && !new_text.is_char_boundary(new_caret) {
            new_caret -= 1;
        }
        self.last_cursor_sync = Some((new_caret, new_text.len(), true));

        self.composer_input.update(cx, |input, cx| {
            let prev_scroll = input.scroll_offset();
            input.replace_all(new_text, window, cx);
            input.set_selected_range(new_caret..new_caret, cx);
            input.set_scroll_offset(prev_scroll, cx);
            input.focus(window, cx);
        });

        match outcome.side_effect {
            AcceptanceSideEffect::None => {}
            AcceptanceSideEffect::RunCommand(cmd_id) => {
                self.execute_builtin_slash(cmd_id, window, cx);
            }
        }
        cx.notify();
    }

    pub(super) fn execute_builtin_slash(
        &mut self,
        id: SlashCommandId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match id {
            SlashCommandId::Compact => self.compact_session_context(cx),
            SlashCommandId::Fork => {
                let last = self.active_session().entries.len().saturating_sub(1);
                self.fork_session_at_turn(last, cx);
            }
            SlashCommandId::Plan => {
                self.toggle_session_mode(SessionMode::Plan, cx);
            }
            SlashCommandId::Research => self.toggle_session_mode(SessionMode::Research, cx),
            SlashCommandId::Chat => self.new_chat_focused(window, cx),
            SlashCommandId::Bypass => self.toggle_bypass_permissions(cx),
            SlashCommandId::Browser => self.toggle_live_view(window, cx),
            SlashCommandId::Files => self.toggle_files(window, cx),
            SlashCommandId::Export => self.export_session_markdown(cx),
            SlashCommandId::Review => self.trigger_diff_review(cx),
            SlashCommandId::Check => self.check_active_work(cx),
            SlashCommandId::Secret => self.open_secret_box("", "", window, cx),
            SlashCommandId::Skill { .. } => {}
        }
    }

    pub(super) fn render_suggestions_dismiss_backdrop(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.suggestions.is_open() || self.suggestions_blocked_by_overlay() {
            return None;
        }
        Some(
            deferred(
                div()
                    .id("suggestions-dismiss-backdrop")
                    .absolute()
                    .inset_0()
                    .block_mouse_except_scroll()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.dismiss_suggestions(window, cx);
                        }),
                    ),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    pub(super) fn capture_suggestions_snapshot(&self) -> Option<SuggestionsCloseSnapshot> {
        if self.suggestions_blocked_by_overlay() {
            return None;
        }
        let token = self.suggestions.active_token.as_ref()?;
        let has_folder = self.has_workspace_folder();
        let commands = if token.trigger == '/' {
            self.cached_slash_catalog.as_slice()
        } else {
            &[]
        };
        let items = self.suggestions.items(
            &self.workspace_file_cache.files,
            self.workspace_file_cache.generation,
            has_folder,
            commands,
        );
        let selected_idx = self
            .suggestions
            .selected_index
            .min(items.len().saturating_sub(1));
        Some(SuggestionsCloseSnapshot {
            trigger: token.trigger,
            query: token.query.clone(),
            has_folder,
            items,
            selected_idx,
        })
    }

    pub(super) fn render_suggestions_popover(
        &self,
        p: &OledPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let vis = self.suggestions_overlay.last_visuals();
        if !vis.visible {
            return None;
        }
        let (trigger, query, has_folder, items, selected_idx) = if vis.interactive {
            let snap = self.capture_suggestions_snapshot()?;
            (
                snap.trigger,
                snap.query,
                snap.has_folder,
                snap.items,
                snap.selected_idx,
            )
        } else if let Some(snap) = self.suggestions_overlay.close_snapshot() {
            (
                snap.trigger,
                snap.query.clone(),
                snap.has_folder,
                snap.items.clone(),
                snap.selected_idx,
            )
        } else {
            return None;
        };

        let no_folder_state = trigger == '@' && !has_folder;

        let (header_icon, header_title) = match trigger {
            '@' => ("icons/files.svg", "Files"),
            '/' => ("icons/terminal.svg", "Commands"),
            _ => ("icons/search.svg", "Suggestions"),
        };

        let count_label = if no_folder_state {
            "No folder".into()
        } else if items.is_empty() {
            "0 matches".into()
        } else if items.len() == 1 {
            "1 match".into()
        } else {
            format!("{} matches", items.len())
        };

        let hover_bg = p.hover;

        let body: AnyElement = if no_folder_state {
            div()
                .id("composer-suggestions-no-folder")
                .w_full()
                .px_3()
                .py_2p5()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    svg()
                        .path("icons/folder.svg")
                        .size(px(13.))
                        .text_color(p.ink_3)
                        .flex_shrink_0(),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(crate::ui::theme::ts(12.))
                        .text_color(p.ink_2)
                        .truncate()
                        .child("No folder selected"),
                )
                .child(
                    action_button(
                        "composer-suggestions-choose-folder",
                        p,
                        ButtonVariant::Secondary,
                        "Choose folder…",
                        px(11.5),
                        crate::ui::palette::corner(5.),
                    )
                    .when(vis.interactive, |d| {
                        d.on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                                this.dismiss_suggestions(window, cx);
                                this.pick_workspace_folder(false, cx);
                            }),
                        )
                    }),
                )
                .into_any_element()
        } else if items.is_empty() {
            let empty_msg = match trigger {
                '@' => format!("No matching files for \"@{}\"", query),
                '/' => format!("No matching commands for \"/{}\"", query),
                _ => "No matches".into(),
            };
            div()
                .id("composer-suggestions-empty")
                .w_full()
                .px_3()
                .py_3()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    svg()
                        .path("icons/search.svg")
                        .size(px(13.))
                        .text_color(p.ink_3)
                        .flex_shrink_0(),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(crate::ui::theme::ts(12.))
                        .text_color(p.ink_2)
                        .truncate()
                        .child(empty_msg),
                )
                .into_any_element()
        } else {
            let rows: Vec<AnyElement> = items
                .iter()
                .enumerate()
                .map(|(idx, item)| {
                    self.render_suggestion_row(
                        idx,
                        item,
                        idx == selected_idx,
                        vis.interactive,
                        p,
                        hover_bg,
                        cx,
                    )
                })
                .collect();

            div()
                .id("composer-suggestions-list")
                .w_full()
                .max_h(px(SUGGESTION_MAX_LIST_H_PX))
                .overflow_y_scroll()
                .track_scroll(&self.suggestions_scroll_handle)
                .child(
                    div()
                        .w_full()
                        .flex_none()
                        .px_1p5()
                        .py(px(SUGGESTION_LIST_PAD_Y_PX))
                        .flex()
                        .flex_col()
                        .gap(px(SUGGESTION_ROW_GAP_PX))
                        .children(rows),
                )
                .into_any_element()
        };

        let header = div()
            .w_full()
            .px_2p5()
            .py_1p5()
            .bg(p.bg_0)
            .border_b_1()
            .border_color(p.line)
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
                        svg()
                            .path(header_icon)
                            .size(px(12.))
                            .text_color(p.ink_2)
                            .flex_shrink_0(),
                    )
                    .child(
                        div()
                            .text_size(crate::ui::theme::ts(11.5))
                            .font_semibold()
                            .text_color(p.ink_1)
                            .truncate()
                            .child(header_title),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(crate::ui::theme::ts(10.5))
                    .text_color(p.ink_3)
                    .child(count_label),
            );

        let footer = div()
            .w_full()
            .px_2p5()
            .py_1()
            .bg(p.bg_0)
            .border_t_1()
            .border_color(p.line)
            .flex()
            .items_center()
            .when(items.is_empty(), |el| el.justify_end())
            .when(!items.is_empty(), |el| {
                el.justify_between().gap_2().child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .min_w_0()
                        .child(suggestion_footer_hint(p, "Up/Down", "Move"))
                        .child(suggestion_footer_hint(p, "Tab", "Apply")),
                )
            })
            .child(suggestion_footer_hint(p, "Esc", "Close"));

        let shadow_color = if p.is_light {
            rgba(0x382e1f14)
        } else {
            rgba(0x00000048)
        };
        let pop_shadow = vec![crate::ui::fluid_overlay::compute_overlay_shadow(
            shadow_color,
            6.0,
            16.0,
            vis.progress,
        )];

        let popover = div()
            .id("composer-suggestions-popover")
            .absolute()
            .bottom_full()
            .left_0()
            .right_0()
            .mb(px((6.0 - vis.slide_y_px).max(0.0)))
            .rounded(crate::ui::palette::corner(9.))
            .bg(p.bg_1)
            .border_1()
            .border_color(p.line_strong)
            .opacity(vis.opacity)
            .shadow(pop_shadow)
            .map(|d| crate::ui::theme::skin(d, crate::ui::theme::tokens::Area::Menus))
            .overflow_hidden()
            .when(vis.interactive, |d| {
                d.occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            })
            .flex()
            .flex_col()
            .child(header)
            .child(body)
            .child(footer);

        Some(deferred(popover).with_priority(3).into_any_element())
    }

    fn render_suggestion_row(
        &self,
        idx: usize,
        item: &SuggestionItem,
        is_selected: bool,
        interactive: bool,
        p: &OledPalette,
        hover_bg: Rgba,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let row_bg = if is_selected { p.signal_soft } else { p.bg_1 };
        let row_border = if is_selected {
            p.signal
        } else {
            rgba(0x00000000)
        };
        let item_clone = item.clone();

        let (icon_path, primary_label, badge_tag, secondary_label): (
            &'static str,
            String,
            Option<String>,
            Option<String>,
        ) = match item {
            SuggestionItem::File(path) => ("icons/files.svg", path.clone(), None, None),
            SuggestionItem::Command(cmd) => {
                let icon = match cmd.id {
                    SlashCommandId::Compact | SlashCommandId::Bypass => "icons/bolt.svg",
                    SlashCommandId::Fork | SlashCommandId::Review => "icons/branch.svg",
                    SlashCommandId::Plan => "icons/compose.svg",
                    SlashCommandId::Check => "icons/check.svg",
                    SlashCommandId::Secret => "icons/muted.svg",
                    SlashCommandId::Chat => "icons/chat.svg",
                    SlashCommandId::Research => "icons/search.svg",
                    SlashCommandId::Browser => "icons/browser.svg",
                    SlashCommandId::Files => "icons/files.svg",
                    SlashCommandId::Export => "icons/copy.svg",
                    SlashCommandId::Skill { .. } => "icons/tools.svg",
                };
                let badge = match cmd.id {
                    SlashCommandId::Skill { .. } => Some(cmd.tag.clone()),
                    _ => None,
                };
                (icon, cmd.name.clone(), badge, Some(cmd.description.clone()))
            }
        };

        let fluid = self.fluid_motion_active();
        let row_key = SharedString::from(format!("composer-suggestion-row-{idx}"));
        let row_hover_target = if is_selected { row_bg } else { hover_bg };
        let (row_vis, _, _) = self.fluid_control_visuals(row_key.as_ref(), row_bg, row_hover_target);

        let base = div()
            .id(ElementId::Name(row_key.clone()))
            .w_full()
            .h(px(SUGGESTION_ROW_HEIGHT_PX))
            .px_2()
            .rounded(crate::ui::palette::corner(6.))
            .bg(row_bg)
            .border_1()
            .border_color(row_border)
            .flex()
            .items_center()
            .justify_between()
            .gap_2();

        let base = if interactive && fluid && !is_selected {
            self.attach_fluid_control(base, row_key, row_vis, cx)
        } else {
            base
        };

        base
            .when(interactive, |d| {
                d.cursor_pointer()
                    .when(!is_selected && !fluid, |s| s.hover(move |h| h.bg(hover_bg)))
                    .when(!fluid, |s| s.active(|a| crate::ui::theme::press(a, 0.84)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.accept_suggestion_item(
                                item_clone.clone(),
                                AcceptanceMode::Click,
                                window,
                                cx,
                            );
                        }),
                    )
            })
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
                            .size(px(12.5))
                            .text_color(if is_selected { p.ink_1 } else { p.ink_3 })
                            .flex_shrink_0(),
                    )
                    .child(
                        div()
                            .text_size(crate::ui::theme::ts(12.))
                            .when(is_selected, |d| d.font_medium())
                            .text_color(p.ink_1)
                            .when(secondary_label.is_some(), |d| d.flex_shrink_0())
                            .when(secondary_label.is_none(), |d| d.truncate())
                            .child(primary_label),
                    )
                    .when_some(badge_tag, |d, tag| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .px(px(4.))
                                .py(px(1.))
                                .rounded(px(3.))
                                .bg(if is_selected { p.bg_2 } else { p.bg_0 })
                                .text_size(crate::ui::theme::ts(9.5))
                                .text_color(if is_selected { p.ink_2 } else { p.ink_3 })
                                .child(tag),
                        )
                    })
                    .when_some(secondary_label, |d, desc| {
                        d.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(crate::ui::theme::ts(11.))
                                .text_color(if is_selected { p.ink_2 } else { p.ink_3 })
                                .truncate()
                                .child(desc),
                        )
                    }),
            )
            .into_any_element()
    }
}

fn suggestion_footer_hint(p: &OledPalette, key: &str, label: &str) -> gpui_kit::Div {
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap_1()
        .child(kbd_chip(p, key))
        .child(
            div()
                .text_size(crate::ui::theme::ts(10.5))
                .text_color(p.ink_3)
                .child(label.to_string()),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AppearanceSettings, SurfaceTheme};
    use crate::ui::palette::ACCENT_PRESETS;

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

    #[test]
    fn selected_suggestion_row_meets_aa_contrast_across_all_surfaces_and_accents() {
        for theme in SurfaceTheme::all() {
            for (name, hex) in ACCENT_PRESETS {
                let mut appearance = AppearanceSettings::default();
                appearance.theme = theme;
                appearance.accent_hex = hex.into();
                let p = OledPalette::from_appearance(&appearance);
                let selected_bg = blend_over(p.signal_soft, p.bg_1);
                assert!(
                    wcag_contrast(p.ink_1, selected_bg) >= 4.5,
                    "selected suggestion title contrast low for {theme:?} / {name}"
                );
                assert!(
                    wcag_contrast(p.ink_2, selected_bg) >= 4.5,
                    "selected suggestion description contrast low for {theme:?} / {name}"
                );
            }
        }
    }
}
