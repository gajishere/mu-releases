use crate::ui::mentions::{
    ComposerToken, IndexedWorkspaceFile, active_token, matching_indexed_files, replace_token,
};
use crate::ui::slash_commands::{
    SlashCommandEntry, SlashCommandId, matching_commands, move_selection,
    resolve_typed_builtin_slash,
};

pub const SUGGESTION_ROW_HEIGHT_PX: f32 = 30.0;
pub const SUGGESTION_ROW_GAP_PX: f32 = 2.0;
pub const SUGGESTION_LIST_PAD_Y_PX: f32 = 4.0;
pub const SUGGESTION_MAX_LIST_H_PX: f32 = 216.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SuggestionItem {
    File(String),
    Command(SlashCommandEntry),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AcceptanceMode {
    Enter,
    Tab,
    Click,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AcceptanceSideEffect {
    None,
    RunCommand(SlashCommandId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcceptanceOutcome {
    pub new_text: String,
    pub new_caret: usize,
    pub side_effect: AcceptanceSideEffect,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SuppressedSnapshot {
    text: String,
    caret: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MentionMatchCache {
    query: String,
    index_len: usize,
    index_gen: u64,
    has_folder: bool,
    matches: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ComposerSuggestionsState {
    pub active_token: Option<ComposerToken>,
    pub selected_index: usize,
    suppressed: Option<SuppressedSnapshot>,
    mention_cache: Option<MentionMatchCache>,
    #[cfg(test)]
    mention_recomputes: usize,
}

impl ComposerSuggestionsState {
    pub fn is_open(&self) -> bool {
        self.active_token.is_some()
    }

    pub fn has_suppressed(&self) -> bool {
        self.suppressed.is_some()
    }

    /// Populates or reuses the cached `@` mention matches keyed on `(query, index_len, index_gen, has_folder)`
    /// so repeated renders, arrow navigation, and selection lookups do not rescan up to 50,000 paths.
    pub fn ensure_mention_cache(
        &mut self,
        file_index: &[IndexedWorkspaceFile],
        index_gen: u64,
        has_folder: bool,
    ) {
        let Some(token) = &self.active_token else {
            self.mention_cache = None;
            return;
        };
        if token.trigger != '@' {
            self.mention_cache = None;
            return;
        }
        if !has_folder {
            self.mention_cache = Some(MentionMatchCache {
                query: token.query.clone(),
                index_len: file_index.len(),
                index_gen,
                has_folder: false,
                matches: Vec::new(),
            });
            return;
        }
        let hit = self.mention_cache.as_ref().is_some_and(|c| {
            c.has_folder
                && c.index_len == file_index.len()
                && c.index_gen == index_gen
                && c.query == token.query
        });
        if hit {
            return;
        }
        let matches = matching_indexed_files(file_index, &token.query);
        #[cfg(test)]
        {
            self.mention_recomputes += 1;
        }
        self.mention_cache = Some(MentionMatchCache {
            query: token.query.clone(),
            index_len: file_index.len(),
            index_gen,
            has_folder: true,
            matches,
        });
    }

    pub fn items(
        &self,
        file_index: &[IndexedWorkspaceFile],
        index_gen: u64,
        has_folder: bool,
        commands: &[SlashCommandEntry],
    ) -> Vec<SuggestionItem> {
        let Some(token) = &self.active_token else {
            return Vec::new();
        };
        match token.trigger {
            '@' => {
                if !has_folder {
                    return Vec::new();
                }
                if let Some(cache) = &self.mention_cache {
                    if cache.has_folder
                        && cache.index_len == file_index.len()
                        && cache.index_gen == index_gen
                        && cache.query == token.query
                    {
                        return cache
                            .matches
                            .iter()
                            .cloned()
                            .map(SuggestionItem::File)
                            .collect();
                    }
                }
                matching_indexed_files(file_index, &token.query)
                    .into_iter()
                    .map(SuggestionItem::File)
                    .collect()
            }
            '/' => matching_commands(commands, &token.query)
                .into_iter()
                .map(SuggestionItem::Command)
                .collect(),
            _ => Vec::new(),
        }
    }

    /// Recomputes suggestions after a user text edit.
    ///
    /// Returns `true` if the suggestion menu is now open.
    pub fn sync_on_edit(
        &mut self,
        text: &str,
        caret: usize,
        selection_empty: bool,
        file_index: &[IndexedWorkspaceFile],
        index_gen: u64,
        has_folder: bool,
        commands: &[SlashCommandEntry],
    ) -> bool {
        if !selection_empty {
            self.active_token = None;
            self.selected_index = 0;
            self.mention_cache = None;
            return false;
        }

        if self
            .suppressed
            .as_ref()
            .is_some_and(|snap| snap.text == text && snap.caret == caret)
        {
            self.active_token = None;
            self.selected_index = 0;
            self.mention_cache = None;
            return false;
        }

        // Any meaningful text change clears prior dismissal/acceptance suppression.
        self.suppressed = None;

        let next = active_token(text, caret);
        self.apply_detected_token(next, file_index, index_gen, has_folder, commands);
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
        file_index: &[IndexedWorkspaceFile],
        index_gen: u64,
        has_folder: bool,
        commands: &[SlashCommandEntry],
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
            self.mention_cache = None;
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
                    self.apply_detected_token(
                        Some(cand),
                        file_index,
                        index_gen,
                        has_folder,
                        commands,
                    );
                    true
                }
            }
            _ => {
                // Caret moved away from the active token (or jumped to a different token).
                self.active_token = None;
                self.selected_index = 0;
                self.mention_cache = None;
                true
            }
        }
    }

    fn apply_detected_token(
        &mut self,
        next: Option<ComposerToken>,
        file_index: &[IndexedWorkspaceFile],
        index_gen: u64,
        has_folder: bool,
        commands: &[SlashCommandEntry],
    ) {
        match next {
            None => {
                self.active_token = None;
                self.selected_index = 0;
                self.mention_cache = None;
            }
            Some(tok) => {
                let same_query = self.active_token.as_ref().is_some_and(|prev| {
                    prev.trigger == tok.trigger
                        && prev.range.start == tok.range.start
                        && prev.query == tok.query
                });
                self.active_token = Some(tok);
                self.ensure_mention_cache(file_index, index_gen, has_folder);
                if !same_query {
                    self.selected_index = 0;
                } else {
                    let count = self.items(file_index, index_gen, has_folder, commands).len();
                    if count == 0 {
                        self.selected_index = 0;
                    } else if self.selected_index >= count {
                        self.selected_index = count - 1;
                    }
                }
            }
        }
    }

    pub fn move_selection(
        &mut self,
        delta: i32,
        file_index: &[IndexedWorkspaceFile],
        index_gen: u64,
        has_folder: bool,
        commands: &[SlashCommandEntry],
    ) -> Option<(usize, usize)> {
        self.ensure_mention_cache(file_index, index_gen, has_folder);
        let count = self.items(file_index, index_gen, has_folder, commands).len();
        if count == 0 {
            self.selected_index = 0;
            return None;
        }
        let next = move_selection(self.selected_index, delta, count);
        self.selected_index = next;
        Some((next, count))
    }

    pub fn selected_item(
        &mut self,
        file_index: &[IndexedWorkspaceFile],
        index_gen: u64,
        has_folder: bool,
        commands: &[SlashCommandEntry],
    ) -> Option<SuggestionItem> {
        self.ensure_mention_cache(file_index, index_gen, has_folder);
        let items = self.items(file_index, index_gen, has_folder, commands);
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
        self.mention_cache = None;
        self.suppressed = Some(SuppressedSnapshot {
            text: text.to_string(),
            caret,
        });
        true
    }

    pub fn mark_accepted(&mut self, new_text: &str, new_caret: usize) {
        self.active_token = None;
        self.selected_index = 0;
        self.mention_cache = None;
        self.suppressed = Some(SuppressedSnapshot {
            text: new_text.to_string(),
            caret: new_caret,
        });
    }

    pub fn clear(&mut self) -> bool {
        let was_open = self.active_token.is_some();
        self.active_token = None;
        self.selected_index = 0;
        self.mention_cache = None;
        self.suppressed = None;
        was_open
    }
}

/// Computes the edited draft, resulting caret byte offset, and side effect for accepting
/// a file mention or slash command. Never submits the draft.
///
/// - `Tab` never runs anything; it always completes the token (`@path ` or `/name `).
/// - `Enter` runs a built-in only when the ENTIRE trimmed draft is a single leading `/`
///   followed by that command's canonical name (case-insensitive, never an alias or partial);
///   otherwise it completes like `Tab`.
/// - `Click` runs a built-in immediately (and inserts skills/files for editing).
pub fn apply_suggestion_acceptance(
    text: &str,
    token: &ComposerToken,
    item: &SuggestionItem,
    mode: AcceptanceMode,
) -> Option<AcceptanceOutcome> {
    match item {
        SuggestionItem::File(path) => {
            let replacement = if path.chars().any(char::is_whitespace) {
                format!("@\"{path}\"")
            } else {
                format!("@{path}")
            };
            let (new_text, new_caret) = replace_token(text, token, &replacement)?;
            Some(AcceptanceOutcome {
                new_text,
                new_caret,
                side_effect: AcceptanceSideEffect::None,
            })
        }
        SuggestionItem::Command(cmd) => {
            let should_run = !cmd.inserts_for_editing
                && (mode == AcceptanceMode::Click
                    || (mode == AcceptanceMode::Enter
                        && resolve_typed_builtin_slash(text, &[]).as_ref() == Some(&cmd.id)));
            if should_run {
                let (new_text, new_caret) = replace_token(text, token, "")?;
                let (new_text, new_caret) = if new_text.trim().is_empty() {
                    (String::new(), 0)
                } else {
                    (new_text, new_caret)
                };
                Some(AcceptanceOutcome {
                    new_text,
                    new_caret,
                    side_effect: AcceptanceSideEffect::RunCommand(cmd.id.clone()),
                })
            } else {
                let replacement = format!("{} ", cmd.name);
                let (new_text, new_caret) = replace_token(text, token, &replacement)?;
                Some(AcceptanceOutcome {
                    new_text,
                    new_caret,
                    side_effect: AcceptanceSideEffect::None,
                })
            }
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

/// Returns true when the composer textarea should be elevated above the priority-1
/// outside-click backdrop so clicking inside the textarea places the caret on the first click,
/// while clicks anywhere else still hit the backdrop and dismiss without click-through.
pub fn should_elevate_composer_textarea(
    suggestions_open: bool,
    other_overlay_open: bool,
) -> bool {
    suggestions_open && !other_overlay_open
}

/// Returns `true` when triggering `/` (Commands) can open slash suggestions without
/// clobbering user input: the draft is empty/whitespace-only or a single valid `/word` token
/// (with optional surrounding whitespace). Operates on a char iterator so callers can inspect
/// a borrowed rope without allocating or copying long drafts on every render.
pub fn is_slash_trigger_applicable(chars: impl IntoIterator<Item = char>) -> bool {
    let mut iter = chars.into_iter().skip_while(|c| c.is_whitespace());
    let Some(first) = iter.next() else {
        return true;
    };
    if first != '/' {
        return false;
    }
    let mut saw_trailing_ws = false;
    for ch in iter {
        if ch.is_whitespace() {
            saw_trailing_ws = true;
        } else if saw_trailing_ws || !SlashCommandEntry::is_valid_slash_name_char(ch) {
            return false;
        }
    }
    true
}

/// Computes the next composer text and caret byte offset when the user triggers `@` (files)
/// or `/` (slash commands & skills) from an interactive hint without clobbering existing text.
/// Returns `None` when the trigger is inapplicable for the current draft (for example `/` while
/// a non-slash prompt is drafted).
pub fn composer_draft_with_trigger(current: &str, trigger: char) -> Option<(String, usize)> {
    match trigger {
        '@' => {
            if active_token(current, current.len()).is_some_and(|t| t.trigger == '@') {
                Some((current.to_string(), current.len()))
            } else if current.is_empty() || current.ends_with(char::is_whitespace) {
                let next = format!("{current}@");
                let caret = next.len();
                Some((next, caret))
            } else {
                let next = format!("{current} @");
                let caret = next.len();
                Some((next, caret))
            }
        }
        '/' => {
            if !is_slash_trigger_applicable(current.chars()) {
                return None;
            }
            if current.trim().is_empty() {
                Some(("/".to_string(), 1))
            } else {
                let caret = current.trim_end().len();
                Some((current.to_string(), caret))
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::SlashSkill;
    use crate::ui::mentions::build_file_index;
    use crate::ui::slash_commands::build_slash_catalog;

    fn test_files() -> Vec<IndexedWorkspaceFile> {
        build_file_index(&[
            "src/main.rs".into(),
            "src/ui/app.rs".into(),
            "Cargo.toml".into(),
        ])
    }

    fn test_commands() -> Vec<SlashCommandEntry> {
        build_slash_catalog(&[SlashSkill {
            id: "s1".into(),
            name: "impeccable".into(),
            description: "Design and polish UI".into(),
            prompt: "Polish UI".into(),
            source: "claude".into(),
            skill_dir: None,
        }])
    }

    #[test]
    fn opens_for_file_mentions_and_slash_commands_and_ignores_emails() {
        let files = test_files();
        let cmds = test_commands();
        let mut s = ComposerSuggestionsState::default();
        assert!(!s.is_open());

        assert!(!s.sync_on_edit("hello world", 11, true, &files, 1, true, &cmds));
        assert!(!s.sync_on_edit("a@b", 3, true, &files, 1, true, &cmds));
        assert!(!s.is_open());

        assert!(s.sync_on_edit("Inspect @ma", 11, true, &files, 1, true, &cmds));
        let items = s.items(&files, 1, true, &cmds);
        assert_eq!(items, vec![SuggestionItem::File("src/main.rs".into())]);

        // No folder selected -> empty items even if index has stale entries
        assert!(s.items(&files, 1, false, &cmds).is_empty());

        // Non-empty selection closes suggestions
        assert!(!s.sync_on_edit("Inspect @ma", 11, false, &files, 1, true, &cmds));
        assert!(!s.is_open());

        // Slash command opens at line start
        assert!(s.sync_on_edit("/rev", 4, true, &files, 1, true, &cmds));
        let slash_items = s.items(&files, 1, true, &cmds);
        assert_eq!(slash_items.len(), 1);
        match &slash_items[0] {
            SuggestionItem::Command(cmd) => assert_eq!(cmd.id, SlashCommandId::Review),
            _ => panic!("expected command"),
        }
    }

    #[test]
    fn dismissal_and_acceptance_suppress_until_next_edit() {
        let files = test_files();
        let cmds = test_commands();
        let mut s = ComposerSuggestionsState::default();

        assert!(s.sync_on_edit("@ma", 3, true, &files, 1, true, &cmds));
        assert!(s.dismiss("@ma", 3));
        assert!(!s.is_open());

        // Identical snapshot stays suppressed
        assert!(!s.sync_on_edit("@ma", 3, true, &files, 1, true, &cmds));
        assert!(!s.is_open());

        // Next edit re-opens
        assert!(s.sync_on_edit("@mai", 4, true, &files, 1, true, &cmds));
        assert!(s.is_open());

        // Acceptance closes and suppresses
        let tok = s.active_token.clone().unwrap();
        let item = s.selected_item(&files, 1, true, &cmds).unwrap();
        let out = apply_suggestion_acceptance("@mai", &tok, &item, AcceptanceMode::Enter).unwrap();
        assert_eq!(out.new_text, "@src/main.rs ");
        assert_eq!(out.new_caret, out.new_text.len());
        s.mark_accepted(&out.new_text, out.new_caret);
        assert!(!s.is_open());
        assert!(!s.sync_on_edit(&out.new_text, out.new_caret, true, &files, 1, true, &cmds));
    }

    #[test]
    fn acceptance_before_punctuation_suppresses_still_valid_token_without_reopening() {
        let files = build_file_index(&["a.rs".into(), "ab.rs".into()]);
        let cmds = test_commands();
        let mut s = ComposerSuggestionsState::default();

        // Caret right after `@a` before `,`: accepting inserts `@a.rs` with caret right before `,`,
        // where `active_token("Check @a.rs, please", 11)` is still `Some(@a.rs)`.
        let draft = "Check @a, please";
        let caret = "Check @a".len();
        assert!(s.sync_on_edit(draft, caret, true, &files, 1, true, &cmds));
        let tok = s.active_token.clone().unwrap();
        let item = SuggestionItem::File("a.rs".into());
        let out = apply_suggestion_acceptance(draft, &tok, &item, AcceptanceMode::Enter).unwrap();
        assert_eq!(out.new_text, "Check @a.rs, please");
        assert_eq!(out.new_caret, "Check @a.rs".len());
        assert!(active_token(&out.new_text, out.new_caret).is_some());

        s.mark_accepted(&out.new_text, out.new_caret);
        assert!(!s.is_open());
        // Queued Change and observe callbacks for the post-accept snapshot must NOT reopen the popover.
        assert!(!s.sync_on_edit(&out.new_text, out.new_caret, true, &files, 1, true, &cmds));
        assert!(!s.is_open());
        assert!(!s.sync_on_cursor_or_selection(
            &out.new_text,
            out.new_caret,
            true,
            &files,
            1,
            true,
            &cmds
        ));
        assert!(!s.is_open());
    }

    #[test]
    fn cursor_movement_away_closes_without_reopening() {
        let files = test_files();
        let cmds = test_commands();
        let mut s = ComposerSuggestionsState::default();

        assert!(s.sync_on_edit("Check @ma later", 9, true, &files, 1, true, &cmds));
        assert!(s.sync_on_cursor_or_selection(
            "Check @ma later",
            15,
            true,
            &files,
            1,
            true,
            &cmds
        ));
        assert!(!s.is_open());

        // Moving caret back without editing must NOT re-open
        assert!(!s.sync_on_cursor_or_selection(
            "Check @ma later",
            9,
            true,
            &files,
            1,
            true,
            &cmds
        ));
        assert!(!s.is_open());
    }

    #[test]
    fn acceptance_safety_rules_for_enter_tab_and_click() {
        let cmds = test_commands();

        // `/s` + Enter must NOT run `/bypass` (or any built-in); it only completes.
        let s_tok = active_token("/s", 2).unwrap();
        let s_top = matching_commands(&cmds, "s").remove(0);
        let s_enter =
            apply_suggestion_acceptance("/s", &s_tok, &SuggestionItem::Command(s_top.clone()), AcceptanceMode::Enter)
                .unwrap();
        assert_eq!(s_enter.side_effect, AcceptanceSideEffect::None);
        assert_eq!(s_enter.new_text, format!("{} ", s_top.name));

        // `/by` + Enter must NOT run `/bypass`; it completes to `/bypass `.
        let by_tok = active_token("/by", 3).unwrap();
        let by_cmd = matching_commands(&cmds, "by").remove(0);
        assert_eq!(by_cmd.id, SlashCommandId::Bypass);
        let by_enter = apply_suggestion_acceptance(
            "/by",
            &by_tok,
            &SuggestionItem::Command(by_cmd.clone()),
            AcceptanceMode::Enter,
        )
        .unwrap();
        assert_eq!(by_enter.new_text, "/bypass ");
        assert_eq!(by_enter.side_effect, AcceptanceSideEffect::None);

        // `/bypass` + Enter DOES run `/bypass`.
        let exact_tok = active_token("/bypass", 7).unwrap();
        let exact_cmd = matching_commands(&cmds, "bypass").remove(0);
        assert_eq!(exact_cmd.id, SlashCommandId::Bypass);
        let exact_enter = apply_suggestion_acceptance(
            "/bypass",
            &exact_tok,
            &SuggestionItem::Command(exact_cmd.clone()),
            AcceptanceMode::Enter,
        )
        .unwrap();
        assert_eq!(exact_enter.new_text, "");
        assert_eq!(exact_enter.new_caret, 0);
        assert_eq!(
            exact_enter.side_effect,
            AcceptanceSideEffect::RunCommand(SlashCommandId::Bypass)
        );

        // Exact alias `/auto` + Enter no longer runs `/bypass`; it completes to `/bypass `.
        let alias_tok = active_token("/auto", 5).unwrap();
        let alias_cmd = matching_commands(&cmds, "auto").remove(0);
        assert_eq!(alias_cmd.id, SlashCommandId::Bypass);
        let alias_enter = apply_suggestion_acceptance(
            "/auto",
            &alias_tok,
            &SuggestionItem::Command(alias_cmd.clone()),
            AcceptanceMode::Enter,
        )
        .unwrap();
        assert_eq!(alias_enter.new_text, "/bypass ");
        assert_eq!(alias_enter.side_effect, AcceptanceSideEffect::None);

        // Tab on `/s`, `/by`, `/bypass`, `/auto` NEVER runs anything; it always completes.
        for (draft, tok, cmd) in [
            ("/s", &s_tok, &s_top),
            ("/by", &by_tok, &by_cmd),
            ("/bypass", &exact_tok, &exact_cmd),
            ("/auto", &alias_tok, &alias_cmd),
        ] {
            let tab_out = apply_suggestion_acceptance(
                draft,
                tok,
                &SuggestionItem::Command(cmd.clone()),
                AcceptanceMode::Tab,
            )
            .unwrap();
            assert_eq!(tab_out.side_effect, AcceptanceSideEffect::None);
            assert_eq!(tab_out.new_text, format!("{} ", cmd.name));
        }

        // Mouse click on a built-in row runs it even for a partial query or alias.
        let rev_tok = active_token("/rev", 4).unwrap();
        let rev_cmd = matching_commands(&cmds, "rev").remove(0);
        let rev_click = apply_suggestion_acceptance(
            "/rev",
            &rev_tok,
            &SuggestionItem::Command(rev_cmd),
            AcceptanceMode::Click,
        )
        .unwrap();
        assert_eq!(rev_click.new_text, "");
        assert_eq!(rev_click.new_caret, 0);
        assert_eq!(
            rev_click.side_effect,
            AcceptanceSideEffect::RunCommand(SlashCommandId::Review)
        );

        let alias_click = apply_suggestion_acceptance(
            "/auto",
            &alias_tok,
            &SuggestionItem::Command(alias_cmd),
            AcceptanceMode::Click,
        )
        .unwrap();
        assert_eq!(alias_click.new_text, "");
        assert_eq!(
            alias_click.side_effect,
            AcceptanceSideEffect::RunCommand(SlashCommandId::Bypass)
        );

        // Skills insert `/name ` for Enter, Tab, and Click alike.
        let skill_tok = active_token("/impeccable", 11).unwrap();
        let skill_cmd = matching_commands(&cmds, "impeccable").remove(0);
        for mode in [AcceptanceMode::Enter, AcceptanceMode::Tab, AcceptanceMode::Click] {
            let skill_out = apply_suggestion_acceptance(
                "/impeccable",
                &skill_tok,
                &SuggestionItem::Command(skill_cmd.clone()),
                mode,
            )
            .unwrap();
            assert_eq!(skill_out.new_text, "/impeccable ");
            assert_eq!(skill_out.new_caret, "/impeccable ".len());
            assert_eq!(skill_out.side_effect, AcceptanceSideEffect::None);
        }
    }

    #[test]
    fn mid_token_caret_after_builtin_prefix_does_not_run_on_enter() {
        let cmds = test_commands();
        // Caret right after `bypass` inside `/bypassLater`: token.query is "bypass",
        // but the entire trimmed draft is "/bypassLater", so Enter must NOT run `/bypass`.
        let draft = "/bypassLater";
        let caret = "/bypass".len();
        let tok = active_token(draft, caret).expect("mid-token slash");
        assert_eq!(tok.query, "bypass");
        let cmd = matching_commands(&cmds, &tok.query).remove(0);
        assert_eq!(cmd.id, SlashCommandId::Bypass);

        let out = apply_suggestion_acceptance(
            draft,
            &tok,
            &SuggestionItem::Command(cmd.clone()),
            AcceptanceMode::Enter,
        )
        .unwrap();
        assert_eq!(out.side_effect, AcceptanceSideEffect::None);
        assert_eq!(out.new_text, "/bypass ");

        // Surrounding whitespace + case-insensitive exact built-in name DOES run on Enter.
        let padded = "  /BYPASS  ";
        let padded_tok = active_token(padded, "  /BYPASS".len()).unwrap();
        let padded_out = apply_suggestion_acceptance(
            padded,
            &padded_tok,
            &SuggestionItem::Command(cmd),
            AcceptanceMode::Enter,
        )
        .unwrap();
        assert_eq!(
            padded_out.side_effect,
            AcceptanceSideEffect::RunCommand(SlashCommandId::Bypass)
        );
        assert_eq!(padded_out.new_text, "");
        assert_eq!(padded_out.new_caret, 0);
    }

    #[test]
    fn mention_cache_reuses_results_until_query_or_index_generation_changes() {
        let files = test_files();
        let cmds = test_commands();
        let mut s = ComposerSuggestionsState::default();

        assert!(s.sync_on_edit("@ma", 3, true, &files, 1, true, &cmds));
        assert_eq!(s.mention_recomputes, 1);

        // Repeated items(), move_selection(), and selected_item() reuse the cache.
        let _ = s.items(&files, 1, true, &cmds);
        let _ = s.move_selection(1, &files, 1, true, &cmds);
        let _ = s.selected_item(&files, 1, true, &cmds);
        assert_eq!(s.mention_recomputes, 1);

        // Bumping index generation invalidates the cache and recomputes once.
        let mut updated_files = files.clone();
        updated_files.push(IndexedWorkspaceFile::new("main_extra.rs".into()));
        s.ensure_mention_cache(&updated_files, 2, true);
        assert_eq!(s.mention_recomputes, 2);
        let items = s.items(&updated_files, 2, true, &cmds);
        assert_eq!(items.len(), 2);
        assert_eq!(s.mention_recomputes, 2);

        // Changing query recomputes once.
        assert!(s.sync_on_edit("@mai", 4, true, &updated_files, 2, true, &cmds));
        assert_eq!(s.mention_recomputes, 3);
    }

    #[test]
    fn file_with_spaces_is_inserted_wrapped_in_double_quotes() {
        let tok = active_token("Read @my", 8).unwrap();
        let out = apply_suggestion_acceptance(
            "Read @my",
            &tok,
            &SuggestionItem::File("docs/my file.rs".into()),
            AcceptanceMode::Tab,
        )
        .unwrap();
        assert_eq!(out.new_text, "Read @\"docs/my file.rs\" ");
        assert_eq!(out.new_caret, out.new_text.len());
        assert_eq!(out.side_effect, AcceptanceSideEffect::None);
    }

    #[test]
    fn suggestion_scroll_keeps_selected_row_within_viewport() {
        let y0 = compute_suggestion_scroll_y(0, 10, 0.0, SUGGESTION_MAX_LIST_H_PX);
        assert_eq!(y0, 0.0);
        let y_last = compute_suggestion_scroll_y(9, 10, y0, SUGGESTION_MAX_LIST_H_PX);
        assert!(y_last < 0.0);
        let y_top = compute_suggestion_scroll_y(0, 10, y_last, SUGGESTION_MAX_LIST_H_PX);
        assert_eq!(y_top, 0.0);
    }

    #[test]
    fn elevate_composer_textarea_only_when_suggestions_open_without_other_overlay() {
        assert!(should_elevate_composer_textarea(true, false));
        assert!(!should_elevate_composer_textarea(false, false));
        assert!(!should_elevate_composer_textarea(true, true));
        assert!(!should_elevate_composer_textarea(false, true));
    }

    #[test]
    fn composer_draft_with_trigger_opens_valid_mention_and_slash_tokens() {
        let (text, caret) = composer_draft_with_trigger("", '@').unwrap();
        assert_eq!(text, "@");
        assert_eq!(caret, 1);
        assert_eq!(active_token(&text, caret).map(|t| t.trigger), Some('@'));

        let (text, caret) = composer_draft_with_trigger("Inspect", '@').unwrap();
        assert_eq!(text, "Inspect @");
        assert_eq!(caret, text.len());
        assert_eq!(active_token(&text, caret).map(|t| t.trigger), Some('@'));

        let (text, caret) = composer_draft_with_trigger("Inspect ", '@').unwrap();
        assert_eq!(text, "Inspect @");
        assert_eq!(caret, text.len());
        assert_eq!(active_token(&text, caret).map(|t| t.trigger), Some('@'));

        // Already inside an @ mention: do not double-insert.
        let (text, caret) = composer_draft_with_trigger("Inspect @src", '@').unwrap();
        assert_eq!(text, "Inspect @src");
        assert_eq!(caret, text.len());
        assert_eq!(active_token(&text, caret).map(|t| t.trigger), Some('@'));

        // Slash opens cleanly on an empty or whitespace-only draft.
        assert!(is_slash_trigger_applicable("".chars()));
        assert!(is_slash_trigger_applicable("   ".chars()));
        let (text, caret) = composer_draft_with_trigger("   ", '/').unwrap();
        assert_eq!(text, "/");
        assert_eq!(caret, 1);
        assert_eq!(active_token(&text, caret).map(|t| t.trigger), Some('/'));

        // Existing single slash token (even with surrounding whitespace) is preserved and opens `/`.
        assert!(is_slash_trigger_applicable("  /help  ".chars()));
        let (text, caret) = composer_draft_with_trigger("  /help  ", '/').unwrap();
        assert_eq!(text, "  /help  ");
        assert_eq!(caret, 7);
        assert_eq!(active_token(&text, caret).map(|t| t.trigger), Some('/'));

        // Non-slash drafts (including ones ending in `@mention`) reject `/` without clobbering.
        assert!(!is_slash_trigger_applicable("Fix login".chars()));
        assert!(!is_slash_trigger_applicable("Fix @src".chars()));
        assert!(!is_slash_trigger_applicable("/help extra".chars()));
        assert!(!is_slash_trigger_applicable("/help!".chars()));
        assert_eq!(composer_draft_with_trigger("Fix login", '/'), None);
        assert_eq!(composer_draft_with_trigger("Fix @src", '/'), None);
    }
}
