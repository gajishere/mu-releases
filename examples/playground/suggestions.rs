use gpui_kit::{
    AnyElement, Context, ElementId, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled,
    component::StyledExt as _, deferred, div, prelude::FluentBuilder as _, px, rgba, svg,
};

use crate::PlaygroundApp;
use crate::mentions::{ComposerToken, active_token, matching_files, replace_token};
use crate::slash_commands::{SlashAction, SlashCommand, matching_commands, move_selection};
use crate::state::ComposerMode;
use crate::ui::palette::OledPalette;
use crate::ui::primitives::kbd_chip;

pub const SUGGESTION_ROW_HEIGHT_PX: f32 = 30.0;
pub const SUGGESTION_ROW_GAP_PX: f32 = 2.0;
pub const SUGGESTION_LIST_PAD_Y_PX: f32 = 4.0;
pub const SUGGESTION_MAX_LIST_H_PX: f32 = 216.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SuggestionItem {
    File(&'static str),
    Command(SlashCommand),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AcceptanceSideEffect {
    None,
    SetMode(ComposerMode),
    OpenModelPicker,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcceptanceOutcome {
    pub new_text: String,
    pub new_caret: usize,
    pub side_effect: AcceptanceSideEffect,
    pub feedback: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SuppressedSnapshot {
    text: String,
    caret: usize,
}

#[derive(Debug, Clone, Default)]
pub struct ComposerSuggestionsState {
    pub active_token: Option<ComposerToken>,
    pub selected_index: usize,
    suppressed: Option<SuppressedSnapshot>,
}

impl ComposerSuggestionsState {
    pub fn is_open(&self) -> bool {
        self.active_token.is_some()
    }

    pub fn items(&self) -> Vec<SuggestionItem> {
        let Some(token) = &self.active_token else {
            return Vec::new();
        };
        match token.trigger {
            '@' => matching_files(&token.query)
                .into_iter()
                .map(SuggestionItem::File)
                .collect(),
            '/' => matching_commands(&token.query)
                .into_iter()
                .map(SuggestionItem::Command)
                .collect(),
            _ => Vec::new(),
        }
    }

    /// Recomputes suggestions after a user text edit.
    ///
    /// Returns `true` if the suggestion menu is now open.
    pub fn sync_on_edit(&mut self, text: &str, caret: usize, selection_empty: bool) -> bool {
        if !selection_empty {
            self.active_token = None;
            self.selected_index = 0;
            return false;
        }

        if self
            .suppressed
            .as_ref()
            .is_some_and(|snap| snap.text == text && snap.caret == caret)
        {
            self.active_token = None;
            self.selected_index = 0;
            return false;
        }

        // Any meaningful text change clears prior dismissal/acceptance suppression.
        self.suppressed = None;

        let next = active_token(text, caret);
        self.apply_detected_token(next);
        self.is_open()
    }

    /// Recomputes or closes an already-open suggestion menu when the caret or selection moves
    /// without a text edit. Never opens a menu on its own.
    ///
    /// Returns `true` if state changed and the UI should repaint.
    pub fn sync_on_cursor_or_selection(
        &mut self,
        text: &str,
        caret: usize,
        selection_empty: bool,
    ) -> bool {
        if !self.is_open() {
            if !selection_empty || active_token(text, caret).is_none() {
                self.suppressed = None;
            }
            return false;
        }

        if !selection_empty {
            self.active_token = None;
            self.selected_index = 0;
            return true;
        }

        let next = active_token(text, caret);
        match (&self.active_token, next) {
            (Some(prev), Some(cand))
                if prev.trigger == cand.trigger && prev.range.start == cand.range.start =>
            {
                if prev == &cand {
                    false
                } else {
                    self.apply_detected_token(Some(cand));
                    true
                }
            }
            _ => {
                // Caret moved away from the active token (or jumped to a different token).
                self.active_token = None;
                self.selected_index = 0;
                true
            }
        }
    }

    fn apply_detected_token(&mut self, next: Option<ComposerToken>) {
        match next {
            None => {
                self.active_token = None;
                self.selected_index = 0;
            }
            Some(tok) => {
                let same_query = self.active_token.as_ref().is_some_and(|prev| {
                    prev.trigger == tok.trigger
                        && prev.range.start == tok.range.start
                        && prev.query == tok.query
                });
                self.active_token = Some(tok);
                if !same_query {
                    self.selected_index = 0;
                } else {
                    let count = self.items().len();
                    if count == 0 {
                        self.selected_index = 0;
                    } else if self.selected_index >= count {
                        self.selected_index = count - 1;
                    }
                }
            }
        }
    }

    pub fn move_selection(&mut self, delta: i32) -> Option<(usize, usize)> {
        let count = self.items().len();
        if count == 0 {
            self.selected_index = 0;
            return None;
        }
        let next = move_selection(self.selected_index, delta, count);
        self.selected_index = next;
        Some((next, count))
    }

    pub fn selected_item(&self) -> Option<SuggestionItem> {
        let items = self.items();
        if items.is_empty() {
            return None;
        }
        items
            .get(self.selected_index)
            .or_else(|| items.first())
            .cloned()
    }

    pub fn dismiss(&mut self, text: &str, caret: usize) -> bool {
        if !self.is_open() {
            return false;
        }
        self.active_token = None;
        self.selected_index = 0;
        self.suppressed = Some(SuppressedSnapshot {
            text: text.to_string(),
            caret,
        });
        true
    }

    pub fn mark_accepted(&mut self, new_text: &str, new_caret: usize) {
        self.active_token = None;
        self.selected_index = 0;
        self.suppressed = Some(SuppressedSnapshot {
            text: new_text.to_string(),
            caret: new_caret,
        });
    }

    pub fn clear(&mut self) -> bool {
        let was_open = self.active_token.is_some();
        self.active_token = None;
        self.selected_index = 0;
        self.suppressed = None;
        was_open
    }
}

/// Computes the edited draft, resulting caret byte offset, and local side effect for accepting
/// a file mention or slash command. Never submits the draft.
pub fn apply_suggestion_acceptance(
    text: &str,
    token: &ComposerToken,
    item: &SuggestionItem,
) -> Option<AcceptanceOutcome> {
    match item {
        SuggestionItem::File(path) => {
            let replacement = format!("@{path}");
            let (new_text, new_caret) = replace_token(text, token, &replacement)?;
            Some(AcceptanceOutcome {
                new_text,
                new_caret,
                side_effect: AcceptanceSideEffect::None,
                feedback: format!("Inserted @{path}."),
            })
        }
        SuggestionItem::Command(cmd) => {
            let (new_text, new_caret) = replace_token(text, token, cmd.replacement)?;
            let (side_effect, feedback) = match cmd.action {
                SlashAction::Plan => (
                    AcceptanceSideEffect::SetMode(ComposerMode::Plan),
                    "Composer mode: Plan.".into(),
                ),
                SlashAction::Build => (
                    AcceptanceSideEffect::SetMode(ComposerMode::Build),
                    "Composer mode: Build.".into(),
                ),
                SlashAction::Model => (
                    AcceptanceSideEffect::OpenModelPicker,
                    "Opened model picker.".into(),
                ),
                SlashAction::Review | SlashAction::Explain | SlashAction::Test => (
                    AcceptanceSideEffect::None,
                    format!("Inserted {} prompt starter.", cmd.name),
                ),
            };
            Some(AcceptanceOutcome {
                new_text,
                new_caret,
                side_effect,
                feedback,
            })
        }
    }
}

/// Computes the vertical scroll offset (<= 0.0) needed to keep `selected_index` visible
/// inside the suggestion list viewport.
pub fn compute_suggestion_scroll_y(
    selected_index: usize,
    item_count: usize,
    current_offset_y: f32,
    viewport_h: f32,
) -> f32 {
    if item_count == 0 || viewport_h <= 0.0 {
        return 0.0;
    }
    let idx = selected_index.min(item_count - 1);
    let stride = SUGGESTION_ROW_HEIGHT_PX + SUGGESTION_ROW_GAP_PX;
    let total_h = SUGGESTION_LIST_PAD_Y_PX * 2.0
        + (item_count as f32) * SUGGESTION_ROW_HEIGHT_PX
        + (item_count.saturating_sub(1) as f32) * SUGGESTION_ROW_GAP_PX;
    let max_scroll = (total_h - viewport_h).max(0.0);
    if max_scroll <= 0.0 {
        return 0.0;
    }

    let row_top = SUGGESTION_LIST_PAD_Y_PX + (idx as f32) * stride;
    let row_bottom = row_top + SUGGESTION_ROW_HEIGHT_PX;
    let visible_top = (-current_offset_y).clamp(0.0, max_scroll);
    let visible_bottom = visible_top + viewport_h;

    let next_scroll_top = if row_top < visible_top {
        (row_top - SUGGESTION_LIST_PAD_Y_PX).max(0.0)
    } else if row_bottom > visible_bottom {
        (row_bottom + SUGGESTION_LIST_PAD_Y_PX - viewport_h).min(max_scroll)
    } else {
        visible_top
    };

    -next_scroll_top.clamp(0.0, max_scroll)
}

impl PlaygroundApp {
    pub(crate) fn render_suggestions_popover(
        &self,
        p: &OledPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let token = self.state.suggestions.active_token.as_ref()?;
        let items = self.state.suggestions.items();
        let selected_idx = self
            .state
            .suggestions
            .selected_index
            .min(items.len().saturating_sub(1));

        let (header_icon, header_title) = match token.trigger {
            '@' => ("icons/files.svg", "Files"),
            '/' => ("icons/terminal.svg", "Commands"),
            _ => ("icons/search.svg", "Suggestions"),
        };

        let count_label = if items.is_empty() {
            "0 matches".into()
        } else if items.len() == 1 {
            "1 match".into()
        } else {
            format!("{} matches", items.len())
        };

        let hover_bg = p.hover;

        let body: AnyElement = if items.is_empty() {
            let empty_msg = match token.trigger {
                '@' => format!("No matching files for \"@{}\"", token.query),
                '/' => format!("No matching commands for \"/{}\"", token.query),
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
                        .text_size(px(12.))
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
                    self.render_suggestion_row(idx, item, idx == selected_idx, p, hover_bg, cx)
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

        let popover = div()
            .id("composer-suggestions-popover")
            .absolute()
            .bottom_full()
            .left_0()
            .right_0()
            .mb(px(6.))
            .rounded(px(9.))
            .bg(p.bg_1)
            .border_1()
            .border_color(p.line_strong)
            .overflow_hidden()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .flex()
            .flex_col()
            // Compact header
            .child(
                div()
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
                                    .text_size(px(11.5))
                                    .font_semibold()
                                    .text_color(p.ink_1)
                                    .truncate()
                                    .child(header_title),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(10.5))
                            .text_color(p.ink_3)
                            .child(count_label),
                    ),
            )
            // Bounded scrollable list or clean empty state
            .child(body)
            // Compact keyboard footer
            .child(
                div()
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
                    .child(suggestion_footer_hint(p, "Esc", "Close")),
            );

        Some(deferred(popover).with_priority(3).into_any_element())
    }

    fn render_suggestion_row(
        &self,
        idx: usize,
        item: &SuggestionItem,
        is_selected: bool,
        p: &OledPalette,
        hover_bg: gpui_kit::Rgba,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let row_bg = if is_selected { p.signal_soft } else { p.bg_1 };
        let row_border = if is_selected {
            p.signal
        } else {
            rgba(0x00000000)
        };
        let item_clone = item.clone();

        let (icon_path, primary_label, secondary_label): (&'static str, String, Option<&'static str>) =
            match item {
                SuggestionItem::File(path) => ("icons/files.svg", (*path).to_string(), None),
                SuggestionItem::Command(cmd) => {
                    let icon = match cmd.action {
                        SlashAction::Plan | SlashAction::Build => "icons/bolt.svg",
                        SlashAction::Model => "icons/palette.svg",
                        SlashAction::Review | SlashAction::Explain | SlashAction::Test => {
                            "icons/terminal.svg"
                        }
                    };
                    (icon, cmd.name.to_string(), Some(cmd.description))
                }
            };

        div()
            .id(ElementId::Name(SharedString::from(format!(
                "composer-suggestion-row-{idx}"
            ))))
            .w_full()
            .h(px(SUGGESTION_ROW_HEIGHT_PX))
            .px_2()
            .rounded(px(6.))
            .bg(row_bg)
            .border_1()
            .border_color(row_border)
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .cursor_pointer()
            .when(!is_selected, |d| d.hover(move |s| s.bg(hover_bg)))
            .active(|s| s.opacity(0.84))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.accept_suggestion_item(item_clone.clone(), window, cx);
                }),
            )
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
                            .text_size(px(12.))
                            .when(is_selected, |d| d.font_medium())
                            .text_color(p.ink_1)
                            .when(secondary_label.is_some(), |d| d.flex_shrink_0())
                            .when(secondary_label.is_none(), |d| d.truncate())
                            .child(primary_label),
                    )
                    .when_some(secondary_label, |d, desc| {
                        d.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(11.))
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
                .text_size(px(10.5))
                .text_color(p.ink_3)
                .child(label.to_string()),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AppearanceSettings, SurfaceTheme};
    use crate::ui::palette::ACCENT_PRESETS;
    use crate::{blend_over, wcag_contrast};

    #[test]
    fn opens_for_file_mentions_and_slash_commands_and_ignores_ordinary_text_or_emails() {
        let mut s = ComposerSuggestionsState::default();
        assert!(!s.is_open());

        // Plain text and email addresses must not open suggestions.
        assert!(!s.sync_on_edit("hello world", 11, true));
        assert!(!s.sync_on_edit("email user@example.com", 22, true));
        assert!(!s.is_open());

        // File mention opens and filters.
        assert!(s.sync_on_edit("Inspect @retry", 14, true));
        let items = s.items();
        assert!(!items.is_empty());
        assert_eq!(items[0], SuggestionItem::File("src/webhook/retry.rs"));

        // Non-empty selection closes suggestions.
        assert!(!s.sync_on_edit("Inspect @retry", 14, false));
        assert!(!s.is_open());

        // Slash command opens at line start, ranking prefix match /plan first.
        assert!(s.sync_on_edit("/pl", 3, true));
        let cmds = s.items();
        assert!(!cmds.is_empty());
        match cmds[0] {
            SuggestionItem::Command(cmd) => assert_eq!(cmd.action, SlashAction::Plan),
            _ => panic!("expected command"),
        }
    }

    #[test]
    fn dismissal_and_acceptance_suppress_until_next_meaningful_edit() {
        let mut s = ComposerSuggestionsState::default();
        assert!(s.sync_on_edit("@retry", 6, true));
        assert!(s.dismiss("@retry", 6));
        assert!(!s.is_open());

        // Identical snapshot stays suppressed.
        assert!(!s.sync_on_edit("@retry", 6, true));
        assert!(!s.is_open());

        // Next meaningful edit clears suppression and re-opens.
        assert!(s.sync_on_edit("@retry.", 7, true));
        assert!(s.is_open());

        // Acceptance closes and suppresses the resulting snapshot.
        let tok = s.active_token.clone().unwrap();
        let item = s.selected_item().unwrap();
        let outcome = apply_suggestion_acceptance("@retry.", &tok, &item).unwrap();
        s.mark_accepted(&outcome.new_text, outcome.new_caret);
        assert!(!s.is_open());
        assert!(!s.sync_on_edit(&outcome.new_text, outcome.new_caret, true));
    }

    #[test]
    fn cursor_movement_away_from_token_closes_stale_suggestions_without_reopening() {
        let mut s = ComposerSuggestionsState::default();
        assert!(s.sync_on_edit("Check @ret later", 10, true));
        assert!(s.is_open());

        // Moving caret onto "later" closes stale suggestions.
        assert!(s.sync_on_cursor_or_selection("Check @ret later", 16, true));
        assert!(!s.is_open());

        // Moving caret back onto @ret without editing must NOT re-open.
        assert!(!s.sync_on_cursor_or_selection("Check @ret later", 10, true));
        assert!(!s.is_open());
    }

    #[test]
    fn acceptance_handles_mentions_mode_actions_model_picker_and_prompt_starters() {
        let text = "Check @retry please";
        let tok = active_token(text, 12).unwrap();
        let out = apply_suggestion_acceptance(
            text,
            &tok,
            &SuggestionItem::File("src/webhook/retry.rs"),
        )
        .unwrap();
        assert_eq!(out.new_text, "Check @src/webhook/retry.rs please");
        assert_eq!(out.side_effect, AcceptanceSideEffect::None);

        // /plan removes token and sets Plan mode.
        let plan_tok = active_token("/plan", 5).unwrap();
        let plan_cmd = matching_commands("plan")[0];
        let plan_out =
            apply_suggestion_acceptance("/plan", &plan_tok, &SuggestionItem::Command(plan_cmd))
                .unwrap();
        assert_eq!(plan_out.new_text, "");
        assert_eq!(plan_out.new_caret, 0);
        assert_eq!(
            plan_out.side_effect,
            AcceptanceSideEffect::SetMode(ComposerMode::Plan)
        );

        // /model removes token and opens model picker.
        let model_tok = active_token("/mod", 4).unwrap();
        let model_cmd = matching_commands("mod")[0];
        let model_out =
            apply_suggestion_acceptance("/mod", &model_tok, &SuggestionItem::Command(model_cmd))
                .unwrap();
        assert_eq!(model_out.new_text, "");
        assert_eq!(model_out.side_effect, AcceptanceSideEffect::OpenModelPicker);

        // /review inserts editable prompt starter without side effects.
        let rev_tok = active_token("/rev", 4).unwrap();
        let rev_cmd = matching_commands("rev")[0];
        let rev_out =
            apply_suggestion_acceptance("/rev", &rev_tok, &SuggestionItem::Command(rev_cmd))
                .unwrap();
        assert!(rev_out.new_text.starts_with(rev_cmd.replacement));
        assert_eq!(rev_out.side_effect, AcceptanceSideEffect::None);
    }

    #[test]
    fn suggestion_scroll_keeps_selected_row_within_viewport() {
        let y0 = compute_suggestion_scroll_y(0, 10, 0.0, SUGGESTION_MAX_LIST_H_PX);
        assert_eq!(y0, 0.0);

        // Moving to last row scrolls down (negative offset).
        let y_last = compute_suggestion_scroll_y(9, 10, y0, SUGGESTION_MAX_LIST_H_PX);
        assert!(y_last < 0.0);

        // Wrapping back to row 0 scrolls back to top.
        let y_top = compute_suggestion_scroll_y(0, 10, y_last, SUGGESTION_MAX_LIST_H_PX);
        assert_eq!(y_top, 0.0);
    }

    #[test]
    fn selected_suggestion_row_meets_aa_contrast_across_all_surfaces_and_accents() {
        for theme in SurfaceTheme::all() {
            for (name, hex) in ACCENT_PRESETS {
                let app = AppearanceSettings {
                    theme,
                    accent_hex: hex.into(),
                    ..AppearanceSettings::default()
                };
                let p = OledPalette::from_appearance(&app);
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
