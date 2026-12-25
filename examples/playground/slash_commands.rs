//! Local slash command catalog, deterministic filtering, and selection navigation
//! for the playground composer.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlashAction {
    Plan,
    Build,
    Model,
    Review,
    Explain,
    Test,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlashCommand {
    pub name: &'static str,
    pub description: &'static str,
    pub action: SlashAction,
    pub replacement: &'static str,
}

struct CatalogEntry {
    command: SlashCommand,
    aliases: &'static [&'static str],
}

const CATALOG: &[CatalogEntry] = &[
    CatalogEntry {
        command: SlashCommand {
            name: "/plan",
            description: "Switch composer to Plan mode",
            action: SlashAction::Plan,
            replacement: "",
        },
        aliases: &["planning", "design", "spec", "roadmap", "architect", "steps"],
    },
    CatalogEntry {
        command: SlashCommand {
            name: "/build",
            description: "Switch composer to Build mode",
            action: SlashAction::Build,
            replacement: "",
        },
        aliases: &["agent", "code", "implement", "edit", "write", "make", "execute"],
    },
    CatalogEntry {
        command: SlashCommand {
            name: "/model",
            description: "Open model picker",
            action: SlashAction::Model,
            replacement: "",
        },
        aliases: &["models", "llm", "provider", "picker", "switch", "ai"],
    },
    CatalogEntry {
        command: SlashCommand {
            name: "/review",
            description: "Insert change review prompt",
            action: SlashAction::Review,
            replacement: "Review this change for risks and edge cases",
        },
        aliases: &["inspect", "audit", "diff", "check", "critique", "pr", "changes"],
    },
    CatalogEntry {
        command: SlashCommand {
            name: "/explain",
            description: "Insert code explanation prompt",
            action: SlashAction::Explain,
            replacement: "Explain how this code works",
        },
        aliases: &["clarify", "describe", "understand", "walkthrough", "summary", "how", "why"],
    },
    CatalogEntry {
        command: SlashCommand {
            name: "/test",
            description: "Insert test proposal prompt",
            action: SlashAction::Test,
            replacement: "Propose relevant tests for this change",
        },
        aliases: &["tests", "testing", "unit", "qa", "verify", "coverage"],
    },
];

/// Returns matching slash commands in deterministic relevance order.
///
/// `query` normally excludes the leading `/`, though a single leading `/`
/// and surrounding whitespace are tolerated. An empty query returns the full
/// catalog in canonical order. Irrelevant queries return an empty `Vec`.
pub fn matching_commands(query: &str) -> Vec<SlashCommand> {
    let trimmed = query.trim();
    let stripped = trimmed.strip_prefix('/').unwrap_or(trimmed);

    if stripped.is_empty() {
        return CATALOG.iter().map(|entry| entry.command).collect();
    }

    let normalized = stripped.to_ascii_lowercase();
    let mut ranked: Vec<(u8, usize, SlashCommand)> = Vec::new();

    for (idx, entry) in CATALOG.iter().enumerate() {
        if let Some(rank) = match_rank(entry, &normalized) {
            ranked.push((rank, idx, entry.command));
        }
    }

    ranked.sort_by_key(|(rank, idx, _)| (*rank, *idx));
    ranked.into_iter().map(|(_, _, cmd)| cmd).collect()
}

fn match_rank(entry: &CatalogEntry, query: &str) -> Option<u8> {
    let bare_name = entry
        .command
        .name
        .strip_prefix('/')
        .unwrap_or(entry.command.name);

    if bare_name == query {
        Some(0)
    } else if bare_name.starts_with(query) {
        Some(1)
    } else if bare_name.contains(query) {
        Some(2)
    } else if entry.aliases.iter().any(|alias| *alias == query) {
        Some(3)
    } else if entry.aliases.iter().any(|alias| alias.starts_with(query)) {
        Some(4)
    } else {
        None
    }
}

/// Moves a selection index by `delta` within `0..count`, wrapping cleanly in
/// either direction. Returns `0` for an empty list and safely clamps invalid
/// out-of-bounds indices before applying `delta`.
pub fn move_selection(index: usize, delta: i32, count: usize) -> usize {
    if count == 0 {
        return 0;
    }

    let current = index.min(count - 1);
    let next = (current as i128 + delta as i128).rem_euclid(count as i128);
    next as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_query_returns_all_commands_in_canonical_order() {
        let commands = matching_commands("");
        let expected_actions = [
            SlashAction::Plan,
            SlashAction::Build,
            SlashAction::Model,
            SlashAction::Review,
            SlashAction::Explain,
            SlashAction::Test,
        ];
        let expected_names = ["/plan", "/build", "/model", "/review", "/explain", "/test"];

        assert_eq!(commands.len(), 6);
        let actions: Vec<SlashAction> = commands.iter().map(|c| c.action).collect();
        let names: Vec<&str> = commands.iter().map(|c| c.name).collect();
        assert_eq!(actions, expected_actions);
        assert_eq!(names, expected_names);

        // Whitespace-only or single leading slash also returns the full catalog.
        assert_eq!(matching_commands("   "), commands);
        assert_eq!(matching_commands("/"), commands);
        assert_eq!(matching_commands(" / "), commands);
    }

    #[test]
    fn descriptions_are_compact_and_distinguish_actions_from_inserts() {
        let commands = matching_commands("");

        for cmd in &commands {
            assert!(cmd.name.starts_with('/'), "name must start with '/': {}", cmd.name);
            assert!(!cmd.description.is_empty());
            assert!(
                cmd.description.len() <= 36,
                "description too wide for 360px layout ({} chars): {}",
                cmd.description.len(),
                cmd.description
            );
            assert_eq!(cmd.description, cmd.description.trim());
        }

        for cmd in &commands[0..3] {
            assert!(
                !cmd.description.to_ascii_lowercase().starts_with("insert"),
                "mode/picker action should not be described as an insert: {}",
                cmd.description
            );
        }

        for cmd in &commands[3..6] {
            assert!(
                cmd.description.to_ascii_lowercase().starts_with("insert"),
                "prompt starter should clearly state it inserts a prompt: {}",
                cmd.description
            );
        }
    }

    #[test]
    fn replacements_match_action_vs_prompt_insert_contract() {
        let commands = matching_commands("");

        // First three are composer mode / model picker actions with empty replacement.
        for cmd in &commands[0..3] {
            assert!(
                matches!(
                    cmd.action,
                    SlashAction::Plan | SlashAction::Build | SlashAction::Model
                ),
                "unexpected action in first three: {:?}",
                cmd.action
            );
            assert_eq!(cmd.replacement, "", "{} must have empty replacement", cmd.name);
        }

        // Last three are editable short prompt starters with no trailing space.
        for cmd in &commands[3..6] {
            assert!(
                matches!(
                    cmd.action,
                    SlashAction::Review | SlashAction::Explain | SlashAction::Test
                ),
                "unexpected action in last three: {:?}",
                cmd.action
            );
            assert!(
                !cmd.replacement.is_empty(),
                "{} must provide a prompt starter",
                cmd.name
            );
            assert_eq!(
                cmd.replacement,
                cmd.replacement.trim(),
                "{} replacement must have no leading/trailing whitespace",
                cmd.name
            );
            assert!(
                !cmd.replacement.ends_with(' '),
                "{} replacement must not have a trailing space",
                cmd.name
            );
            assert!(
                !cmd.replacement.contains('\n'),
                "{} replacement should be a single-line starter",
                cmd.name
            );
        }
    }

    #[test]
    fn case_insensitive_name_and_leading_slash_matching() {
        let plan_upper = matching_commands("PLAN");
        assert_eq!(plan_upper.len(), 1);
        assert_eq!(plan_upper[0].action, SlashAction::Plan);

        let model_mixed = matching_commands("MoDeL");
        assert_eq!(model_mixed.len(), 1);
        assert_eq!(model_mixed[0].action, SlashAction::Model);

        let review_with_slash = matching_commands("/ReViEw");
        assert_eq!(review_with_slash.len(), 1);
        assert_eq!(review_with_slash[0].action, SlashAction::Review);

        let explain_trimmed = matching_commands("  explain  ");
        assert_eq!(explain_trimmed.len(), 1);
        assert_eq!(explain_trimmed[0].action, SlashAction::Explain);
    }

    #[test]
    fn intent_aliases_match_expected_commands() {
        let cases = [
            ("tests", SlashAction::Test),
            ("TESTS", SlashAction::Test),
            ("inspect", SlashAction::Review),
            ("insp", SlashAction::Review),
            ("models", SlashAction::Model),
            ("provider", SlashAction::Model),
            ("agent", SlashAction::Build),
            ("implement", SlashAction::Build),
            ("clarify", SlashAction::Explain),
            ("roadmap", SlashAction::Plan),
        ];

        for (query, expected) in cases {
            let results = matching_commands(query);
            assert!(
                !results.is_empty(),
                "expected alias query {:?} to match {:?}",
                query,
                expected
            );
            assert_eq!(
                results[0].action, expected,
                "expected alias query {:?} to rank {:?} first, got {:?}",
                query, expected, results
            );
        }
    }

    #[test]
    fn ordering_prefers_name_prefix_over_substring_and_aliases() {
        // "p" is a name prefix for /plan, substring of /explain, and alias prefix for /model ("picker"/"provider") & /review ("pr").
        let p_results = matching_commands("p");
        let p_actions: Vec<SlashAction> = p_results.iter().map(|c| c.action).collect();
        assert_eq!(p_actions[0], SlashAction::Plan);
        assert_eq!(p_actions[1], SlashAction::Explain);
        assert!(p_actions.contains(&SlashAction::Model));
        assert!(p_actions.contains(&SlashAction::Review));

        // "e" is a name prefix for /explain, substring of /model, /review, /test, and alias prefix for /build ("edit"/"execute").
        let e_results = matching_commands("e");
        let e_actions: Vec<SlashAction> = e_results.iter().map(|c| c.action).collect();
        assert_eq!(e_actions[0], SlashAction::Explain);
        assert_eq!(
            &e_actions[1..4],
            &[SlashAction::Model, SlashAction::Review, SlashAction::Test]
        );
        assert_eq!(e_actions[4], SlashAction::Build);

        // "m" is a name prefix for /model and alias prefix for /build ("make").
        let m_results = matching_commands("m");
        let m_actions: Vec<SlashAction> = m_results.iter().map(|c| c.action).collect();
        assert_eq!(m_actions, vec![SlashAction::Model, SlashAction::Build]);

        // Deterministic repeated calls.
        assert_eq!(matching_commands("p"), p_results);
        assert_eq!(matching_commands("e"), e_results);
    }

    #[test]
    fn irrelevant_queries_return_empty() {
        for query in [
            "zzzz",
            "weather",
            "commit",
            "deploy",
            "12345",
            "//",
            "plan extra",
            "notacommand",
        ] {
            assert!(
                matching_commands(query).is_empty(),
                "expected no matches for irrelevant query {:?}",
                query
            );
        }
    }

    #[test]
    fn navigation_wraps_in_both_directions_and_handles_bounds_safely() {
        // Empty list always returns 0 regardless of index or delta.
        assert_eq!(move_selection(0, 1, 0), 0);
        assert_eq!(move_selection(0, -1, 0), 0);
        assert_eq!(move_selection(42, 5, 0), 0);
        assert_eq!(move_selection(usize::MAX, i32::MIN, 0), 0);

        // Single-item list always stays at 0.
        assert_eq!(move_selection(0, 1, 1), 0);
        assert_eq!(move_selection(0, -1, 1), 0);
        assert_eq!(move_selection(9, 3, 1), 0);

        // Standard forward and backward movement with wrap.
        assert_eq!(move_selection(0, 1, 6), 1);
        assert_eq!(move_selection(5, 1, 6), 0);
        assert_eq!(move_selection(0, -1, 6), 5);
        assert_eq!(move_selection(2, -1, 6), 1);
        assert_eq!(move_selection(3, 0, 6), 3);

        // Multi-step wraps in both directions.
        assert_eq!(move_selection(4, 10, 6), 2);
        assert_eq!(move_selection(1, -8, 6), 5);

        // Invalid out-of-bounds indices are clamped safely into range before stepping.
        assert_eq!(move_selection(10, 0, 3), 2);
        assert_eq!(move_selection(10, 1, 3), 0);
        assert_eq!(move_selection(10, -1, 3), 1);

        // Extreme values never overflow or panic and stay within 0..count.
        assert!(move_selection(usize::MAX, i32::MAX, 6) < 6);
        assert!(move_selection(usize::MAX, i32::MIN, 6) < 6);
        assert!(move_selection(0, i32::MIN, 6) < 6);
        assert!(move_selection(0, i32::MAX, 6) < 6);
    }
}
