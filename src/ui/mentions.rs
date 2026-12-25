use std::ops::Range;

pub const MAX_MENTION_RESULTS: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComposerToken {
    pub range: Range<usize>,
    pub trigger: char,
    pub query: String,
}

/// Precomputed lowercase path metadata for a workspace file so filtering on every keystroke
/// does not allocate a lowercase copy of every path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedWorkspaceFile {
    pub path: String,
    pub path_lower: String,
    pub basename_start: usize,
}

impl IndexedWorkspaceFile {
    pub fn new(path: String) -> Self {
        let path_lower = path.to_lowercase();
        let basename_start = path_lower.rfind('/').map_or(0, |i| i + 1);
        Self {
            path,
            path_lower,
            basename_start,
        }
    }

    pub fn basename_lower(&self) -> &str {
        &self.path_lower[self.basename_start..]
    }
}

pub fn build_file_index(files: &[String]) -> Vec<IndexedWorkspaceFile> {
    files
        .iter()
        .map(|p| IndexedWorkspaceFile::new(p.clone()))
        .collect()
}

/// Tracks the indexed files for the active session's workspace folder.
/// Uses `Option<String>` for `cached_dir` so "invalidated / no cache" (`None`) is distinct from
/// "empty working directory / no folder" (`Some("")`).
#[derive(Debug, Clone, Default)]
pub struct WorkspaceFileIndexCache {
    pub cached_dir: Option<String>,
    pub files: Vec<IndexedWorkspaceFile>,
    pub has_folder: bool,
    pub generation: u64,
}

impl WorkspaceFileIndexCache {
    /// Clears cached files and marks the cache invalid so the next sync re-evaluates even
    /// when the new session has an empty working directory.
    pub fn invalidate(&mut self) {
        self.cached_dir = None;
        self.files.clear();
        self.has_folder = false;
        self.generation = self.generation.wrapping_add(1);
    }

    /// Synchronizes cache metadata with the active session directory.
    /// Returns `Some(scan_gen)` when the caller should spawn a background scan for `dir`.
    pub fn prepare_for_dir(&mut self, dir: &str, is_valid_dir: bool) -> Option<u64> {
        if self.cached_dir.as_deref() == Some(dir) {
            return None;
        }
        self.cached_dir = Some(dir.to_string());
        self.files.clear();
        self.has_folder = is_valid_dir;
        self.generation = self.generation.wrapping_add(1);
        is_valid_dir.then_some(self.generation)
    }

    /// Applies a background scan result only if the cache still targets `dir` with the same
    /// scan generation and still has a valid folder.
    #[cfg(test)]
    pub fn apply_scan_result(
        &mut self,
        dir: &str,
        expected_gen: u64,
        index: Vec<IndexedWorkspaceFile>,
    ) -> bool {
        if !self.has_folder {
            return false;
        }
        self.apply_scan_outcome(dir, expected_gen, true, index)
    }

    /// Applies a background scan outcome (including whether `dir` actually existed on disk)
    /// only if the cache still targets `dir` with the same scan generation.
    pub fn apply_scan_outcome(
        &mut self,
        dir: &str,
        expected_gen: u64,
        is_valid_dir: bool,
        index: Vec<IndexedWorkspaceFile>,
    ) -> bool {
        if self.cached_dir.as_deref() != Some(dir) || self.generation != expected_gen {
            return false;
        }
        self.has_folder = is_valid_dir;
        self.files = if is_valid_dir { index } else { Vec::new() };
        self.generation = self.generation.wrapping_add(1);
        true
    }
}

fn is_trailing_punctuation(c: char, body_prefix: &str, after_caret: bool) -> bool {
    match c {
        ',' | ';' | '!' | '?' => true,
        '.' => after_caret,
        ')' => !body_prefix.contains('('),
        ']' => !body_prefix.contains('['),
        '}' => !body_prefix.contains('{'),
        '>' => !body_prefix.contains('<'),
        '\'' | '"' => after_caret,
        _ => false,
    }
}

fn is_valid_mention_body_char(c: char) -> bool {
    !c.is_whitespace()
}

fn is_valid_slash_body_char(c: char) -> bool {
    crate::ui::slash_commands::SlashCommandEntry::is_valid_slash_name_char(c)
}

fn is_valid_trigger_position(text: &str, trigger: char, start: usize) -> bool {
    if !text.is_char_boundary(start) || start >= text.len() {
        return false;
    }

    match trigger {
        '@' => {
            if start == 0 {
                true
            } else {
                text[..start]
                    .chars()
                    .next_back()
                    .is_some_and(char::is_whitespace)
            }
        }
        '/' => text[..start].chars().all(char::is_whitespace),
        _ => false,
    }
}

fn is_valid_body(trigger: char, body: &str) -> bool {
    match trigger {
        '@' => body.chars().all(is_valid_mention_body_char),
        '/' => body.chars().all(is_valid_slash_body_char),
        _ => false,
    }
}

/// Checks whether `caret` lies inside a quoted `@"..."` (closed or unclosed) mention token
/// on the current line.
fn active_quoted_mention(text: &str, caret: usize) -> Option<ComposerToken> {
    let line_start = text[..caret].rfind(['\n', '\r']).map_or(0, |i| i + 1);
    let line_end = text[caret..]
        .find(['\n', '\r'])
        .map_or(text.len(), |rel| caret + rel);

    let line = &text[line_start..line_end];
    let mut scan = 0usize;
    while scan < line.len() {
        let abs = line_start + scan;
        if line[scan..].starts_with("@\"") && is_valid_trigger_position(text, '@', abs) {
            let inner_start = abs + 2;
            let close_rel = text[inner_start..line_end].find('"');
            let (token_end, inner_end) = match close_rel {
                Some(rel) => (inner_start + rel + 1, inner_start + rel),
                None => (line_end, line_end),
            };
            if caret >= inner_start && caret <= token_end {
                let query_end = caret.min(inner_end);
                return Some(ComposerToken {
                    range: abs..token_end,
                    trigger: '@',
                    query: text[inner_start..query_end].to_string(),
                });
            }
            scan = token_end - line_start;
            continue;
        }
        let ch = line[scan..].chars().next()?;
        scan += ch.len_utf8();
    }
    None
}

pub fn active_token(text: &str, caret: usize) -> Option<ComposerToken> {
    if caret > text.len() || !text.is_char_boundary(caret) {
        return None;
    }

    if let Some(quoted) = active_quoted_mention(text, caret) {
        return Some(quoted);
    }

    let before_caret = &text[..caret];
    let word_start = before_caret
        .char_indices()
        .rev()
        .find(|&(_, c)| c.is_whitespace())
        .map_or(0, |(idx, c)| idx + c.len_utf8());

    if caret == word_start {
        return None;
    }

    let trigger = text[word_start..].chars().next()?;
    if trigger != '@' && trigger != '/' {
        return None;
    }

    if !is_valid_trigger_position(text, trigger, word_start) {
        return None;
    }

    let body_start = word_start + trigger.len_utf8();
    if caret < body_start {
        return None;
    }

    let raw_word_end = text[caret..]
        .char_indices()
        .find(|&(_, c)| c.is_whitespace())
        .map_or(text.len(), |(rel_idx, _)| caret + rel_idx);

    // Slash commands only open when the whole trimmed draft is a single `/word` token.
    if trigger == '/' && !text[raw_word_end..].chars().all(char::is_whitespace) {
        return None;
    }

    let mut token_end = raw_word_end;
    while token_end > body_start {
        let Some(last) = text[body_start..token_end].chars().next_back() else {
            break;
        };
        let prefix = &text[body_start..token_end - last.len_utf8()];
        if is_trailing_punctuation(last, prefix, token_end > caret) {
            token_end -= last.len_utf8();
        } else {
            break;
        }
    }

    if caret > token_end {
        return None;
    }

    let body = &text[body_start..token_end];
    if !is_valid_body(trigger, body) {
        return None;
    }

    Some(ComposerToken {
        range: word_start..token_end,
        trigger,
        query: text[body_start..caret].to_string(),
    })
}

pub fn replace_token(
    text: &str,
    token: &ComposerToken,
    replacement: &str,
) -> Option<(String, usize)> {
    let start = token.range.start;
    let end = token.range.end;

    if start > end
        || end > text.len()
        || !text.is_char_boundary(start)
        || !text.is_char_boundary(end)
    {
        return None;
    }

    let is_quoted_mention = token.trigger == '@' && text[start..end].starts_with("@\"");
    let prefix_len = token.trigger.len_utf8() + usize::from(is_quoted_mention);
    let query_caret = start
        .checked_add(prefix_len)?
        .checked_add(token.query.len())?;

    if query_caret > end || active_token(text, query_caret).as_ref() != Some(token) {
        return None;
    }

    let before = &text[..start];
    let after = &text[end..];

    if replacement.is_empty() {
        let trimmed_after = after.strip_prefix(' ').unwrap_or(after);
        let mut out = String::with_capacity(before.len() + trimmed_after.len());
        out.push_str(before);
        out.push_str(trimmed_after);
        return Some((out, start));
    }

    let mut out = String::with_capacity(before.len() + replacement.len() + after.len() + 1);
    out.push_str(before);

    let effective_replacement = if after.starts_with(' ') {
        replacement.strip_suffix(' ').unwrap_or(replacement)
    } else {
        replacement
    };
    out.push_str(effective_replacement);

    let new_caret = if token.trigger == '@' {
        if after.is_empty() {
            if !effective_replacement.ends_with(' ') {
                out.push(' ');
            }
            out.len()
        } else if after.starts_with(' ') {
            out.len() + 1
        } else {
            out.len()
        }
    } else {
        out.len()
    };

    out.push_str(after);
    Some((out, new_caret))
}

/// Filters and ranks pre-indexed workspace files with zero per-file allocations:
/// 1. File-name prefix match
/// 2. File-name substring match
/// 3. Path substring match
/// Ties break by shorter path first, then original index. Capped at 8 results.
pub fn matching_indexed_files(index: &[IndexedWorkspaceFile], query: &str) -> Vec<String> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return index
            .iter()
            .take(MAX_MENTION_RESULTS)
            .map(|entry| entry.path.clone())
            .collect();
    }

    let q_lower = trimmed.to_lowercase();
    let mut best: Vec<(u8, usize, usize)> = Vec::with_capacity(MAX_MENTION_RESULTS);

    for (idx, entry) in index.iter().enumerate() {
        let basename = entry.basename_lower();
        let rank = if basename.starts_with(&q_lower) {
            0
        } else if basename.contains(&q_lower) {
            1
        } else if entry.path_lower.contains(&q_lower) {
            2
        } else {
            continue;
        };
        let key = (rank, entry.path.len(), idx);
        if best.len() == MAX_MENTION_RESULTS {
            if key >= best[MAX_MENTION_RESULTS - 1] {
                continue;
            }
            best.pop();
        }
        let pos = best.partition_point(|existing| *existing < key);
        best.insert(pos, key);
    }

    best.into_iter()
        .map(|(_, _, idx)| index[idx].path.clone())
        .collect()
}

/// Filters and ranks workspace files directly from a `&[String]` slice.
/// Prefer `matching_indexed_files` on hot paths so lowercasing is precomputed once.
#[allow(dead_code)]
pub fn matching_files(files: &[String], query: &str) -> Vec<String> {
    let index = build_file_index(files);
    matching_indexed_files(&index, query)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_mention_at_start_and_after_whitespace() {
        let t1 = active_token("@ret", 4).expect("mention at start");
        assert_eq!(
            t1,
            ComposerToken {
                range: 0..4,
                trigger: '@',
                query: "ret".to_string(),
            }
        );

        let t2 = active_token("Check @src/webhook/retry.rs", 27).expect("nested path mention");
        assert_eq!(
            t2,
            ComposerToken {
                range: 6..27,
                trigger: '@',
                query: "src/webhook/retry.rs".to_string(),
            }
        );

        let t3 = active_token("Line 1\n\t@", 9).expect("empty query after tab");
        assert_eq!(
            t3,
            ComposerToken {
                range: 8..9,
                trigger: '@',
                query: String::new(),
            }
        );
    }

    #[test]
    fn mid_token_caret_captures_whole_range_and_prefix_query() {
        let text = "Inspect @src/webhook/retry.rs now";
        let caret = "Inspect @src/web".len();
        let token = active_token(text, caret).expect("mid-token mention");
        assert_eq!(
            token,
            ComposerToken {
                range: 8..29,
                trigger: '@',
                query: "src/web".to_string(),
            }
        );

        let slash_text = "  /review";
        let slash_caret = "  /rev".len();
        let slash_token = active_token(slash_text, slash_caret).expect("mid-token slash");
        assert_eq!(
            slash_token,
            ComposerToken {
                range: 2..9,
                trigger: '/',
                query: "rev".to_string(),
            }
        );

        // Slash token with trailing text in the draft must NOT open, even when caret is inside the first word.
        assert_eq!(active_token("/plan more text", "/pl".len()), None);
        assert_eq!(active_token("  /review changes", "  /rev".len()), None);
        assert_eq!(active_token("/plan\nsecond line", "/pl".len()), None);
    }

    #[test]
    fn preserves_trailing_punctuation_and_rejects_caret_after_punctuation() {
        let text = "Check @retry, please!";
        let caret = "Check @ret".len();
        let token = active_token(text, caret).expect("mention before comma");
        assert_eq!(
            token,
            ComposerToken {
                range: 6..12,
                trigger: '@',
                query: "ret".to_string(),
            }
        );

        assert_eq!(active_token(text, "Check @retry,".len()), None);

        let dotted = "See @src/webhook/retry.rs.";
        let dotted_caret = "See @src/web".len();
        let dotted_token = active_token(dotted, dotted_caret).expect("mention before period");
        assert_eq!(dotted_token.range, 4..25);
        assert_eq!(dotted_token.query, "src/web");

        let typing_dot = "See @retry.";
        let typing_token =
            active_token(typing_dot, typing_dot.len()).expect("typing extension dot");
        assert_eq!(typing_token.range, 4..11);
        assert_eq!(typing_token.query, "retry.");
    }

    #[test]
    fn handles_unicode_multiline_and_invalid_utf8_indices() {
        let text = "こんにちは 🚀\n  @ret\n次の行";
        let caret = "こんにちは 🚀\n  @ret".len();
        let token = active_token(text, caret).expect("unicode multiline mention");
        assert_eq!(&text[token.range.clone()], "@ret");
        assert_eq!(token.query, "ret");

        // Replacing with multi-byte text before and after never panics
        let (replaced, new_caret) =
            replace_token(text, &token, "@src/main.rs").expect("replace unicode");
        assert_eq!(replaced, "こんにちは 🚀\n  @src/main.rs\n次の行");
        assert!(replaced.is_char_boundary(new_caret));

        // Inside multi-byte UTF-8 character 'こ' (3 bytes)
        assert_eq!(active_token(text, 1), None);
        assert_eq!(active_token(text, 2), None);
        // Out of bounds
        assert_eq!(active_token(text, text.len() + 1), None);

        // Slash on a second line must NOT open because draft has other text.
        let slash_multiline = "前の行\n  /rev";
        assert_eq!(active_token(slash_multiline, slash_multiline.len()), None);
    }

    #[test]
    fn excludes_emails_urls_paths_non_leading_slash_and_terminal_whitespace() {
        assert_eq!(active_token("a@b", 3), None);
        assert_eq!(active_token("email user@example.com", 22), None);
        assert_eq!(active_token("user@example.com", 8), None);
        assert_eq!(active_token("(@retry)", 7), None);

        assert_eq!(active_token("https://example.com/@retry", 26), None);
        assert_eq!(active_token("http://localhost/foo", 20), None);

        assert_eq!(active_token("/src/foo", 8), None);
        assert_eq!(active_token("/src/foo", 4), None);
        assert_eq!(active_token("/src/", 5), None);
        assert_eq!(active_token("//comment", 9), None);

        assert_eq!(active_token("run /review", 11), None);
        assert_eq!(active_token("first\nrun /review", 17), None);
        assert_eq!(active_token("first\n/review", 13), None);

        assert_eq!(active_token("@retry ", 7), None);
        assert_eq!(active_token("/review ", 8), None);
        assert_eq!(active_token("  @retry", 2), None);
        assert_eq!(active_token("", 0), None);
    }

    #[test]
    fn allows_special_path_characters_slash_colon_dot_and_quoted_spaces() {
        // Special characters in `@` paths
        let nextjs = "Check @app/[id]/page.tsx";
        let t_next = active_token(nextjs, nextjs.len()).expect("bracket path");
        assert_eq!(t_next.range, 6..nextjs.len());
        assert_eq!(t_next.query, "app/[id]/page.tsx");

        let mid_bracket = "Check @app/[id]";
        let t_mid_bracket = active_token(mid_bracket, mid_bracket.len()).expect("closing bracket");
        assert_eq!(t_mid_bracket.query, "app/[id]");

        let svelte = "Check @+page.svelte";
        let t_svelte = active_token(svelte, svelte.len()).expect("plus path");
        assert_eq!(t_svelte.query, "+page.svelte");

        let parens = "Check @a(b)";
        let t_parens = active_token(parens, parens.len()).expect("paren path");
        assert_eq!(t_parens.query, "a(b)");

        // Colon and dot in `/` commands
        let plugin = "/plugin:skill";
        let t_plugin = active_token(plugin, plugin.len()).expect("colon slash");
        assert_eq!(t_plugin.trigger, '/');
        assert_eq!(t_plugin.query, "plugin:skill");

        let dotted_cmd = "/v1.2";
        let t_dotted = active_token(dotted_cmd, dotted_cmd.len()).expect("dot slash");
        assert_eq!(t_dotted.trigger, '/');
        assert_eq!(t_dotted.query, "v1.2");

        // Quoted `@"..."` paths with spaces (unclosed while typing and closed)
        let unclosed = "Open @\"my fi";
        let t_unclosed = active_token(unclosed, unclosed.len()).expect("unclosed quoted mention");
        assert_eq!(t_unclosed.range, 5..unclosed.len());
        assert_eq!(t_unclosed.trigger, '@');
        assert_eq!(t_unclosed.query, "my fi");

        let (replaced, caret) =
            replace_token(unclosed, &t_unclosed, "@\"my file.rs\"").expect("replace quoted");
        assert_eq!(replaced, "Open @\"my file.rs\" ");
        assert_eq!(caret, replaced.len());
        assert_eq!(active_token(&replaced, caret), None);

        let closed = "Open @\"my file.rs\" now";
        let mid_caret = "Open @\"my fi".len();
        let t_closed = active_token(closed, mid_caret).expect("closed quoted mention");
        assert_eq!(t_closed.range, 5.."Open @\"my file.rs\"".len());
        assert_eq!(t_closed.query, "my fi");

        let (replaced_mid, caret_mid) =
            replace_token(closed, &t_closed, "@\"my final.rs\"").expect("replace closed quoted");
        assert_eq!(replaced_mid, "Open @\"my final.rs\" now");
        assert_eq!(caret_mid, "Open @\"my final.rs\" ".len());
        assert_eq!(active_token(&replaced_mid, caret_mid), None);
    }

    #[test]
    fn replace_mention_adds_space_at_end_and_avoids_double_spacing() {
        let text = "Check @ret";
        let token = active_token(text, text.len()).unwrap();
        let (updated, caret) =
            replace_token(text, &token, "@src/webhook/retry.rs").expect("replace at end");
        assert_eq!(updated, "Check @src/webhook/retry.rs ");
        assert_eq!(caret, updated.len());
        assert_eq!(active_token(&updated, caret), None);

        let mid = "Check @ret in detail";
        let mid_token = active_token(mid, "Check @ret".len()).unwrap();
        let (updated_mid, caret_mid) =
            replace_token(mid, &mid_token, "@src/webhook/retry.rs").expect("replace mid");
        assert_eq!(updated_mid, "Check @src/webhook/retry.rs in detail");
        assert_eq!(caret_mid, "Check @src/webhook/retry.rs ".len());
        assert_eq!(active_token(&updated_mid, caret_mid), None);

        let punct = "Check @ret, please";
        let punct_token = active_token(punct, "Check @ret".len()).unwrap();
        let (updated_punct, caret_punct) =
            replace_token(punct, &punct_token, "@src/webhook/retry.rs").expect("replace punct");
        assert_eq!(updated_punct, "Check @src/webhook/retry.rs, please");
        assert_eq!(caret_punct, "Check @src/webhook/retry.rs".len());
    }

    #[test]
    fn replace_rejects_stale_and_invalid_ranges_without_panic() {
        let original = "Check @retry now";
        let token = active_token(original, 12).unwrap();

        assert_eq!(
            replace_token("Check @other now", &token, "@src/webhook/retry.rs"),
            None
        );
        assert_eq!(
            replace_token("Check", &token, "@src/webhook/retry.rs"),
            None
        );

        let stale_mention = active_token("Check @re", "Check @re".len()).unwrap();
        assert_eq!(
            replace_token("Check @retry", &stale_mention, "@src/webhook/retry.rs"),
            None
        );

        let stale_slash = active_token("/pl", "/pl".len()).unwrap();
        assert_eq!(replace_token("/plan", &stale_slash, ""), None);

        let unicode = "あいうえお";
        let bad_utf8 = ComposerToken {
            range: 1..4,
            trigger: '@',
            query: String::new(),
        };
        assert_eq!(replace_token(unicode, &bad_utf8, "@src/main.rs"), None);
    }

    #[test]
    fn matching_files_ranks_basename_prefix_then_basename_sub_then_path_sub_and_caps_at_8() {
        let files: Vec<String> = vec![
            "a/deep/folder/main_helper.rs".into(),
            "src/ma/other.rs".into(),
            "src/ui/main.rs".into(),
            "src/format_main.rs".into(),
            "main.rs".into(),
            "src/main_extra.rs".into(),
            "src/sub/ma_1.rs".into(),
            "src/sub/ma_2.rs".into(),
            "src/sub/ma_3.rs".into(),
            "src/sub/ma_4.rs".into(),
            "src/sub/ma_5.rs".into(),
        ];

        let matches = matching_files(&files, "ma");
        assert_eq!(matches.len(), 8);
        // Rank 0 (basename starts with "ma"), shorter paths first:
        assert_eq!(matches[0], "main.rs");
        assert_eq!(matches[1], "src/ui/main.rs");
        assert_eq!(matches[2], "src/sub/ma_1.rs");

        // Verify explicit tier ordering on a small set:
        let small: Vec<String> = vec![
            "src/ma/other.rs".into(),      // path substring only (rank 2)
            "src/format_main.rs".into(),   // basename substring (rank 1)
            "src/ui/main.rs".into(),       // basename prefix, longer (rank 0)
            "main.rs".into(),              // basename prefix, shorter (rank 0)
        ];
        assert_eq!(
            matching_files(&small, "MA"),
            vec![
                "main.rs".to_string(),
                "src/ui/main.rs".to_string(),
                "src/format_main.rs".to_string(),
                "src/ma/other.rs".to_string(),
            ]
        );

        // Empty query caps at 8
        assert_eq!(matching_files(&files, "").len(), 8);
        // Non-matching query
        assert!(matching_files(&files, "does_not_exist").is_empty());
    }

    #[test]
    fn workspace_file_index_cache_clears_on_no_folder_and_ignores_stale_results() {
        let mut cache = WorkspaceFileIndexCache::default();
        assert_eq!(cache.cached_dir, None);
        assert!(!cache.has_folder);

        // Index workspace A.
        let gen_a = cache
            .prepare_for_dir("/repo/a", true)
            .expect("valid dir should trigger scan");
        assert!(cache.has_folder);
        assert!(cache.apply_scan_result(
            "/repo/a",
            gen_a,
            build_file_index(&["src/main.rs".into(), "Cargo.toml".into()]),
        ));
        assert_eq!(cache.files.len(), 2);

        // Creating a session with no folder invalidates the cache (`None`), clearing files
        // and `has_folder` together so `prepare_for_dir("", false)` never skips invalidation.
        cache.invalidate();
        assert_eq!(cache.cached_dir, None);
        assert!(cache.files.is_empty());
        assert!(!cache.has_folder);
        assert_eq!(cache.prepare_for_dir("", false), None);
        assert_eq!(cache.cached_dir.as_deref(), Some(""));
        assert!(cache.files.is_empty());
        assert!(!cache.has_folder);

        // Late background result from `/repo/a` must be ignored now that active dir is `""`.
        assert!(!cache.apply_scan_result(
            "/repo/a",
            gen_a,
            build_file_index(&["stale.rs".into()]),
        ));
        assert!(cache.files.is_empty());
        assert!(!cache.has_folder);

        // Overlapping scan: starting a new scan for `/repo/b` rejects an earlier scan for `/repo/a`.
        let gen_a2 = cache.prepare_for_dir("/repo/a", true).unwrap();
        let gen_b = cache.prepare_for_dir("/repo/b", true).unwrap();
        assert!(!cache.apply_scan_result(
            "/repo/a",
            gen_a2,
            build_file_index(&["a_only.rs".into()]),
        ));
        assert!(cache.files.is_empty());
        assert!(cache.apply_scan_result(
            "/repo/b",
            gen_b,
            build_file_index(&["b_only.rs".into()]),
        ));
        assert_eq!(cache.files.len(), 1);
        assert_eq!(cache.files[0].path, "b_only.rs");
    }

    #[test]
    fn workspace_file_index_cache_handles_missing_dir_without_rescanning() {
        let mut cache = WorkspaceFileIndexCache::default();
        // Optimistically schedule scan for a non-empty path without touching the FS on UI thread.
        let gen_missing = cache
            .prepare_for_dir("/repo/missing", true)
            .expect("non-empty dir schedules background scan");
        assert!(cache.has_folder);

        // Background task reports `!p.is_dir()`: cache records `has_folder = false` while keeping
        // `cached_dir` set so subsequent frames do not re-trigger scans.
        assert!(cache.apply_scan_outcome(
            "/repo/missing",
            gen_missing,
            false,
            build_file_index(&["ignored.rs".into()]),
        ));
        assert_eq!(cache.cached_dir.as_deref(), Some("/repo/missing"));
        assert!(!cache.has_folder);
        assert!(cache.files.is_empty());
        assert_eq!(cache.prepare_for_dir("/repo/missing", true), None);
    }

    #[test]
    fn matching_indexed_files_top_k_matches_full_sort_on_large_index() {
        let mut paths = Vec::with_capacity(500);
        for i in 0..200 {
            paths.push(format!("deep/path/foo/item_{i:03}.rs"));
        }
        for i in 0..200 {
            paths.push(format!("src/x_foo_{i:03}.rs"));
        }
        for i in 0..100 {
            paths.push(format!("dir_{:02}/foo_{i:03}.rs", i % 5));
        }
        paths.push("foo.rs".into());
        paths.push("a/foo.rs".into());
        let index = build_file_index(&paths);

        let top8 = matching_indexed_files(&index, "foo");
        assert_eq!(top8.len(), MAX_MENTION_RESULTS);
        assert_eq!(top8[0], "foo.rs");
        assert_eq!(top8[1], "a/foo.rs");
        // Next entries are rank 0 basename-prefix matches of shortest equal length in index order.
        assert_eq!(top8[2], "dir_00/foo_000.rs");
        assert_eq!(top8[3], "dir_01/foo_001.rs");
    }
}
