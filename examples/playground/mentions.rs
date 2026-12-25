use std::ops::Range;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComposerToken {
    pub range: Range<usize>,
    pub trigger: char,
    pub query: String,
}

const SAMPLE_FILES: &[&str] = &[
    "src/webhook/retry.rs",
    "tests/webhook_retry.rs",
    "src/webhook/delivery.rs",
    "src/webhook/signature.rs",
    "src/webhook/queue.rs",
    "src/webhook/mod.rs",
    "src/config/webhook.rs",
    "src/http/client.rs",
    "docs/webhook-retries.md",
    "Cargo.toml",
];

fn is_trailing_punctuation(c: char) -> bool {
    matches!(
        c,
        ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}' | '"' | '\'' | '>'
    )
}

fn is_valid_mention_body_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '/' | '.' | '_' | '-')
}

fn is_valid_slash_body_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-')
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
        '/' => {
            let line_start = text[..start].rfind(['\n', '\r']).map_or(0, |i| i + 1);
            text[line_start..start].chars().all(char::is_whitespace)
        }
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

pub fn active_token(text: &str, caret: usize) -> Option<ComposerToken> {
    if caret > text.len() || !text.is_char_boundary(caret) {
        return None;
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

    let mut token_end = raw_word_end;
    while token_end > body_start {
        let Some(last) = text[body_start..token_end].chars().next_back() else {
            break;
        };
        if is_trailing_punctuation(last) || (token_end > caret && last == '.') {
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

    let query_caret = start
        .checked_add(token.trigger.len_utf8())?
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

fn normalize_alnum(input: &str) -> String {
    input
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn split_keywords(input: &str) -> Vec<&str> {
    input
        .split(|c: char| !c.is_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect()
}

pub fn matching_files(query: &str) -> Vec<&'static str> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return SAMPLE_FILES.to_vec();
    }

    let q_lower = trimmed.to_lowercase();
    let dir_only = q_lower.ends_with('/');
    let q_norm = normalize_alnum(&q_lower);
    let q_tokens = split_keywords(&q_lower);

    let mut ranked: Vec<(u8, usize, &'static str)> = SAMPLE_FILES
        .iter()
        .enumerate()
        .filter_map(|(idx, &path)| {
            let path_lower = path.to_lowercase();
            let basename_lower = path_lower.rsplit('/').next().unwrap_or(&path_lower);
            let base_norm = normalize_alnum(basename_lower);
            let path_norm = normalize_alnum(&path_lower);
            let base_tokens = split_keywords(basename_lower);
            let path_tokens = split_keywords(&path_lower);

            let rank = if basename_lower == q_lower || path_lower == q_lower {
                0
            } else if basename_lower.starts_with(&q_lower) {
                1
            } else if path_lower.starts_with(&q_lower) {
                2
            } else if dir_only {
                if path_lower.contains(&q_lower) {
                    4
                } else {
                    return None;
                }
            } else if (!q_norm.is_empty() && base_norm.starts_with(&q_norm))
                || (!q_tokens.is_empty()
                    && q_tokens
                        .iter()
                        .all(|qt| base_tokens.iter().any(|bt| bt.starts_with(qt))))
            {
                3
            } else if path_lower.contains(&q_lower) {
                4
            } else if !q_tokens.is_empty()
                && q_tokens
                    .iter()
                    .all(|qt| path_tokens.iter().any(|pt| pt.starts_with(qt)))
            {
                5
            } else if (!q_norm.is_empty() && path_norm.contains(&q_norm))
                || (!q_tokens.is_empty() && q_tokens.iter().all(|qt| path_lower.contains(qt)))
            {
                6
            } else {
                return None;
            };

            Some((rank, idx, path))
        })
        .collect();

    ranked.sort_by_key(|&(rank, idx, _)| (rank, idx));
    ranked.into_iter().map(|(_, _, path)| path).collect()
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

        let slash_text = "  /review changes";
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

        // Inside multi-byte UTF-8 character 'こ' (3 bytes)
        assert_eq!(active_token(text, 1), None);
        assert_eq!(active_token(text, 2), None);
        // Out of bounds
        assert_eq!(active_token(text, text.len() + 1), None);

        let slash_multiline = "前の行\n  /rev";
        let slash_token =
            active_token(slash_multiline, slash_multiline.len()).expect("slash on second line");
        assert_eq!(&slash_multiline[slash_token.range.clone()], "/rev");
        assert_eq!(slash_token.trigger, '/');
        assert_eq!(slash_token.query, "rev");
    }

    #[test]
    fn handles_multiple_mentions_independently() {
        let text = "Compare @src/webhook/retry.rs and @tests/webhook_retry.rs";
        let first_caret = "Compare @src/web".len();
        let first = active_token(text, first_caret).expect("first mention");
        assert_eq!(&text[first.range.clone()], "@src/webhook/retry.rs");
        assert_eq!(first.query, "src/web");

        let second_caret = "Compare @src/webhook/retry.rs and @tests/web".len();
        let second = active_token(text, second_caret).expect("second mention");
        assert_eq!(&text[second.range.clone()], "@tests/webhook_retry.rs");
        assert_eq!(second.query, "tests/web");
    }

    #[test]
    fn excludes_emails_urls_paths_non_leading_slash_and_terminal_whitespace() {
        // Emails and malformed @
        assert_eq!(active_token("email user@example.com", 22), None);
        assert_eq!(active_token("user@example.com", 8), None);
        assert_eq!(active_token("@user@example.com", 5), None);
        assert_eq!(active_token("(@retry)", 7), None);

        // URLs
        assert_eq!(active_token("https://example.com/@retry", 26), None);
        assert_eq!(active_token("@https://example.com", 20), None);
        assert_eq!(active_token("http://localhost/foo", 20), None);

        // Ordinary filesystem paths with /
        assert_eq!(active_token("/src/foo", 8), None);
        assert_eq!(active_token("/src/foo", 4), None);
        assert_eq!(active_token("/src/", 5), None);
        assert_eq!(active_token("//comment", 9), None);
        assert_eq!(active_token("/file.rs", 8), None);

        // Non-leading slash on line
        assert_eq!(active_token("run /review", 11), None);
        assert_eq!(active_token("first\nrun /review", 17), None);

        // Terminal whitespace or caret before trigger
        assert_eq!(active_token("@retry ", 7), None);
        assert_eq!(active_token("/review ", 8), None);
        assert_eq!(active_token("  @retry", 2), None);
        assert_eq!(active_token("", 0), None);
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

        // Existing following space: avoid double spacing and advance past space
        let mid = "Check @ret in detail";
        let mid_token = active_token(mid, "Check @ret".len()).unwrap();
        let (updated_mid, caret_mid) =
            replace_token(mid, &mid_token, "@src/webhook/retry.rs").expect("replace mid");
        assert_eq!(updated_mid, "Check @src/webhook/retry.rs in detail");
        assert_eq!(caret_mid, "Check @src/webhook/retry.rs ".len());
        assert_eq!(active_token(&updated_mid, caret_mid), None);

        // Following punctuation: preserve punctuation with no stray space
        let punct = "Check @ret, please";
        let punct_token = active_token(punct, "Check @ret".len()).unwrap();
        let (updated_punct, caret_punct) =
            replace_token(punct, &punct_token, "@src/webhook/retry.rs").expect("replace punct");
        assert_eq!(updated_punct, "Check @src/webhook/retry.rs, please");
        assert_eq!(caret_punct, "Check @src/webhook/retry.rs".len());
    }

    #[test]
    fn replace_slash_empty_and_non_empty() {
        // Empty replacement removes token and at most one following space
        let text = "/clear keep this";
        let token = active_token(text, 6).unwrap();
        let (updated, caret) = replace_token(text, &token, "").expect("clear slash");
        assert_eq!(updated, "keep this");
        assert_eq!(caret, 0);

        // Two spaces after slash: only one separator space is removed
        let double_space = "/clear  indented";
        let ds_token = active_token(double_space, 6).unwrap();
        let (updated_ds, caret_ds) = replace_token(double_space, &ds_token, "").unwrap();
        assert_eq!(updated_ds, " indented");
        assert_eq!(caret_ds, 0);

        // Newline after slash is preserved
        let multiline = "intro\n/clear\nbody";
        let ml_token = active_token(multiline, "intro\n/clear".len()).unwrap();
        let (updated_ml, caret_ml) = replace_token(multiline, &ml_token, "").unwrap();
        assert_eq!(updated_ml, "intro\n\nbody");
        assert_eq!(caret_ml, "intro\n".len());

        // Non-empty slash replacement
        let expand = "/rev";
        let expand_token = active_token(expand, expand.len()).unwrap();
        let (updated_expand, caret_expand) =
            replace_token(expand, &expand_token, "Review this change").unwrap();
        assert_eq!(updated_expand, "Review this change");
        assert_eq!(caret_expand, "Review this change".len());

        let expand_with_rest = "/rev @src/webhook/retry.rs";
        let rest_token = active_token(expand_with_rest, 4).unwrap();
        let (updated_rest, caret_rest) =
            replace_token(expand_with_rest, &rest_token, "Review this change").unwrap();
        assert_eq!(updated_rest, "Review this change @src/webhook/retry.rs");
        assert_eq!(caret_rest, "Review this change".len());
    }

    #[test]
    fn replace_rejects_stale_and_invalid_ranges_without_panic() {
        let original = "Check @retry now";
        let token = active_token(original, 12).unwrap();

        // Stale text: token content changed
        assert_eq!(
            replace_token("Check @other now", &token, "@src/webhook/retry.rs"),
            None
        );

        // Stale text: shortened past range end
        assert_eq!(
            replace_token("Check", &token, "@src/webhook/retry.rs"),
            None
        );

        // Stale text: mention extended into a longer word
        let stale_mention = active_token("Check @re", "Check @re".len()).unwrap();
        assert_eq!(
            replace_token("Check @retry", &stale_mention, "@src/webhook/retry.rs"),
            None
        );

        // Stale text: slash command extended into a longer word
        let stale_slash = active_token("/pl", "/pl".len()).unwrap();
        assert_eq!(replace_token("/plan", &stale_slash, "Plan"), None);
        assert_eq!(replace_token("/plan now", &stale_slash, ""), None);

        // Stale text: empty-query trigger extended into a word
        let stale_bare_mention = active_token("Check @", "Check @".len()).unwrap();
        assert_eq!(
            replace_token("Check @retry", &stale_bare_mention, "@src/webhook/retry.rs"),
            None
        );

        // Legitimate mid-token replacement still works
        let mid_text = "Inspect @src/webhook/retry.rs now";
        let mid_token = active_token(mid_text, "Inspect @src/web".len()).unwrap();
        let (mid_updated, mid_caret) =
            replace_token(mid_text, &mid_token, "@src/webhook/delivery.rs")
                .expect("mid-token mention replace");
        assert_eq!(mid_updated, "Inspect @src/webhook/delivery.rs now");
        assert_eq!(mid_caret, "Inspect @src/webhook/delivery.rs ".len());

        // Invalid UTF-8 boundary
        let unicode = "あいうえお";
        let bad_utf8 = ComposerToken {
            range: 1..4,
            trigger: '@',
            query: String::new(),
        };
        assert_eq!(replace_token(unicode, &bad_utf8, "@src/webhook/retry.rs"), None);

        // Reversed range
        let reversed = ComposerToken {
            range: 5..2,
            trigger: '@',
            query: String::new(),
        };
        assert_eq!(replace_token(original, &reversed, "@src/webhook/retry.rs"), None);

        // Unsupported trigger
        let bad_trigger = ComposerToken {
            range: 6..12,
            trigger: '#',
            query: "retry".to_string(),
        };
        assert_eq!(
            replace_token(original, &bad_trigger, "@src/webhook/retry.rs"),
            None
        );
    }

    #[test]
    fn matching_files_ranks_sensibly_and_deterministically() {
        let all = matching_files("");
        assert!(all.len() >= 8 && all.len() <= 10);
        assert_eq!(all[0], "src/webhook/retry.rs");
        assert_eq!(all[1], "tests/webhook_retry.rs");

        // Basename prefix ranks ahead of non-prefix keyword matches
        let ret = matching_files("ret");
        assert_eq!(
            ret,
            vec![
                "src/webhook/retry.rs",
                "tests/webhook_retry.rs",
                "docs/webhook-retries.md",
            ]
        );

        // Case-insensitive basename prefix
        assert_eq!(matching_files("CARGO"), vec!["Cargo.toml"]);
        assert_eq!(
            matching_files("RETRY"),
            vec!["src/webhook/retry.rs", "tests/webhook_retry.rs"]
        );

        // Path prefix
        let src_webhook = matching_files("src/webhook/");
        assert_eq!(src_webhook[0], "src/webhook/retry.rs");
        assert!(src_webhook.iter().all(|p| p.starts_with("src/webhook/")));

        // Punctuation-tolerant keyword matching
        let punct = matching_files("webhook-retry");
        assert!(punct.contains(&"tests/webhook_retry.rs"));
        assert!(punct.contains(&"src/webhook/retry.rs"));

        let spaced = matching_files("webhook retry");
        assert!(spaced.contains(&"tests/webhook_retry.rs"));
        assert!(spaced.contains(&"src/webhook/retry.rs"));

        // Non-matching and punctuation-only queries
        assert!(matching_files("does_not_exist").is_empty());
        assert!(matching_files("---").is_empty());
    }
}
