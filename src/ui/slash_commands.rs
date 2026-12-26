//! Slash command catalog builder, deterministic filtering, and selection navigation
//! for the production composer.

use crate::config::SlashSkill;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlashCommandId {
    Compact,
    Fork,
    Plan,
    Research,
    Chat,
    Bypass,
    Browser,
    Files,
    Export,
    Review,
    Check,
    Secret,
    Skill { name: String, source: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlashCommandEntry {
    pub id: SlashCommandId,
    pub name: String,
    pub description: String,
    pub tag: String,
    pub aliases: Vec<String>,
    /// `true` for skills that insert `/<name> ` into the composer for editing;
    /// `false` for built-in commands that run immediately and clear the token.
    pub inserts_for_editing: bool,
}

impl SlashCommandEntry {
    fn builtin(
        id: SlashCommandId,
        name: &str,
        description: &str,
        aliases: &[&str],
    ) -> Self {
        Self {
            id,
            name: name.to_string(),
            description: description.to_string(),
            tag: "cmd".to_string(),
            aliases: aliases.iter().map(|s| (*s).to_string()).collect(),
            inserts_for_editing: false,
        }
    }
    /// Returns `true` when `c` is allowed in the body of a `/command` token.
    pub fn is_valid_slash_name_char(c: char) -> bool {
        c.is_alphanumeric() || matches!(c, '_' | '-' | ':' | '.')
    }
}

/// Extracts the bare command name if and only if the ENTIRE trimmed draft is a single
/// leading `/` followed by one or more valid slash-name characters (no whitespace,
/// no second `/`, no path separators).
pub fn single_slash_token_name(raw_text: &str) -> Option<&str> {
    let trimmed = raw_text.trim();
    let body = trimmed.strip_prefix('/')?;
    if body.is_empty() || body.starts_with('/') {
        return None;
    }
    if !body.chars().all(SlashCommandEntry::is_valid_slash_name_char) {
        return None;
    }
    Some(body)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypedSlashResolution {
    /// Entire trimmed draft is a single `/name` matching a built-in command.
    Builtin(SlashCommandId),
    /// Entire trimmed draft is a single `/name` matching neither a built-in nor any skill.
    UnknownCommand(String),
    /// Not a single slash token, or a single `/skill` matching an available skill.
    SendAsPrompt,
}

pub fn has_skill_named(skills: &[SlashSkill], target: &str) -> bool {
    skills.iter().any(|sk| {
        sk.name
            .trim()
            .trim_start_matches('/')
            .eq_ignore_ascii_case(target)
    })
}

/// Classifies a directly submitted draft for slash handling.
/// If a user/discovered skill is named `review`, `research` or `chat`, that name resolves as `SendAsPrompt` so the skill wins.
pub fn resolve_typed_slash(raw_text: &str, skills: &[SlashSkill]) -> TypedSlashResolution {
    let Some(name) = single_slash_token_name(raw_text) else {
        return TypedSlashResolution::SendAsPrompt;
    };
    let builtin = match name.to_ascii_lowercase().as_str() {
        "compact" => Some(SlashCommandId::Compact),
        "fork" => Some(SlashCommandId::Fork),
        "plan" => Some(SlashCommandId::Plan),
        "research" if !has_skill_named(skills, "research") => Some(SlashCommandId::Research),
        "chat" if !has_skill_named(skills, "chat") => Some(SlashCommandId::Chat),
        "bypass" => Some(SlashCommandId::Bypass),
        "browser" => Some(SlashCommandId::Browser),
        "files" => Some(SlashCommandId::Files),
        "export" => Some(SlashCommandId::Export),
        "review" if !has_skill_named(skills, "review") => Some(SlashCommandId::Review),
        "check" if !has_skill_named(skills, "check") => Some(SlashCommandId::Check),
        "secret" if !has_skill_named(skills, "secret") => Some(SlashCommandId::Secret),
        _ => None,
    };
    if let Some(id) = builtin {
        return TypedSlashResolution::Builtin(id);
    }
    if has_skill_named(skills, name) {
        return TypedSlashResolution::SendAsPrompt;
    }
    TypedSlashResolution::UnknownCommand(format!("/{name}"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnknownSlashSubmitDecision {
    WarnAndArm { armed_draft: String, notice: String },
    SendAsText,
}

/// Pure confirm-on-second-Enter decision for an unknown single `/token` draft.
/// First Enter arms confirmation for the exact draft; a second Enter with the same
/// unchanged draft sends it as normal prompt text.
pub fn decide_unknown_slash_submit(
    raw_draft: &str,
    unknown_cmd: &str,
    armed_draft: Option<&str>,
) -> UnknownSlashSubmitDecision {
    if armed_draft == Some(raw_draft) {
        UnknownSlashSubmitDecision::SendAsText
    } else {
        UnknownSlashSubmitDecision::WarnAndArm {
            armed_draft: raw_draft.to_string(),
            notice: format!("Unknown command {unknown_cmd}. Press Enter again to send it as text."),
        }
    }
}

/// Resolves a draft to a built-in command if and only if the ENTIRE trimmed draft is a
/// single leading `/` followed by a built-in command's exact name (case-insensitive, no aliases).
/// Shared by both suggestion Enter acceptance and typed submit so the two paths cannot disagree.
pub fn resolve_typed_builtin_slash(raw_text: &str, skills: &[SlashSkill]) -> Option<SlashCommandId> {
    match resolve_typed_slash(raw_text, skills) {
        TypedSlashResolution::Builtin(id) => Some(id),
        _ => None,
    }
}

/// Builds the production slash command catalog from the built-ins plus discovered skills.
/// If a skill is named `review`, `research` or `chat`, that built-in is omitted so the user's skill wins.
pub fn build_slash_catalog(skills: &[SlashSkill]) -> Vec<SlashCommandEntry> {
    let user_has_review_skill = has_skill_named(skills, "review");
    let mut out = Vec::with_capacity(9 + skills.len());
    out.push(SlashCommandEntry::builtin(
        SlashCommandId::Compact,
        "/compact",
        "Compact conversation context",
        &["compress", "summarize", "context"],
    ));
    out.push(SlashCommandEntry::builtin(
        SlashCommandId::Fork,
        "/fork",
        "Fork this session into a parallel branch",
        &["branch", "split"],
    ));
    out.push(SlashCommandEntry::builtin(
        SlashCommandId::Plan,
        "/plan",
        "Toggle read-only Plan mode",
        &["planning", "readonly"],
    ));
    if !has_skill_named(skills, "research") {
        out.push(SlashCommandEntry::builtin(
            SlashCommandId::Research,
            "/research",
            "Research mode on or off, or /research [--quick|--deep] [--web|--project] [--sites a.com,b.org] <question>",
            &["investigate", "sources", "report"],
        ));
    }
    if !has_skill_named(skills, "chat") {
        out.push(SlashCommandEntry::builtin(
            SlashCommandId::Chat,
            "/chat",
            "New chat with one model, no project",
            &["ask", "question", "talk"],
        ));
    }
    out.push(SlashCommandEntry::builtin(
        SlashCommandId::Bypass,
        "/bypass",
        "Toggle Bypass Permissions mode",
        &["permissions", "auto"],
    ));
    out.push(SlashCommandEntry::builtin(
        SlashCommandId::Browser,
        "/browser",
        "Toggle Live Browser & Desktop View",
        &["live", "web", "preview"],
    ));
    out.push(SlashCommandEntry::builtin(
        SlashCommandId::Files,
        "/files",
        "Toggle File Explorer & Code Previewer",
        &["explorer", "tree"],
    ));
    out.push(SlashCommandEntry::builtin(
        SlashCommandId::Export,
        "/export",
        "Export session to Markdown",
        &["markdown", "md", "save"],
    ));
    if !user_has_review_skill {
        out.push(SlashCommandEntry::builtin(
            SlashCommandId::Review,
            "/review",
            "Run read-only review of working tree diff",
            &["diff", "audit", "inspect", "changes"],
        ));
    }
    if !has_skill_named(skills, "check") {
        out.push(SlashCommandEntry::builtin(
            SlashCommandId::Check,
            "/check",
            "Run this project's tests, or /check with <command>",
            &["test", "proof", "verify"],
        ));
    }
    if !has_skill_named(skills, "secret") {
        out.push(SlashCommandEntry::builtin(
            SlashCommandId::Secret,
            "/secret",
            "Give agents a key or password they can use but never see",
            &["key", "password", "token", "env"],
        ));
    }

    for sk in skills {
        let bare = sk.name.trim().trim_start_matches('/');
        if bare.is_empty() {
            continue;
        }
        let source = if sk.source.trim().is_empty() {
            "skill".to_string()
        } else {
            sk.source.clone()
        };
        let description = if sk.description.trim().is_empty() {
            format!("Insert /{bare} skill prompt")
        } else {
            sk.description.trim().to_string()
        };
        out.push(SlashCommandEntry {
            id: SlashCommandId::Skill {
                name: bare.to_string(),
                source: source.clone(),
            },
            name: format!("/{bare}"),
            description,
            tag: source,
            aliases: Vec::new(),
            inserts_for_editing: true,
        });
    }

    out
}

/// Returns matching slash commands in deterministic relevance order.
///
/// `query` normally excludes the leading `/`, though a single leading `/`
/// and surrounding whitespace are tolerated. An empty query returns the full
/// catalog in canonical order. Irrelevant queries return an empty `Vec`.
pub fn matching_commands(catalog: &[SlashCommandEntry], query: &str) -> Vec<SlashCommandEntry> {
    let trimmed = query.trim();
    let stripped = trimmed.strip_prefix('/').unwrap_or(trimmed);

    if stripped.is_empty() {
        return catalog.to_vec();
    }

    let normalized = stripped.to_ascii_lowercase();
    let mut ranked: Vec<(u8, usize, &SlashCommandEntry)> = Vec::new();

    for (idx, entry) in catalog.iter().enumerate() {
        if let Some(rank) = match_rank(entry, &normalized) {
            ranked.push((rank, idx, entry));
        }
    }

    ranked.sort_by_key(|(rank, idx, _)| (*rank, *idx));
    ranked.into_iter().map(|(_, _, cmd)| cmd.clone()).collect()
}

pub fn match_rank(entry: &SlashCommandEntry, query: &str) -> Option<u8> {
    let bare_name = entry
        .name
        .strip_prefix('/')
        .unwrap_or(&entry.name)
        .to_ascii_lowercase();

    if bare_name == query {
        Some(0)
    } else if bare_name.starts_with(query) {
        Some(1)
    } else if entry
        .aliases
        .iter()
        .any(|alias| alias.eq_ignore_ascii_case(query))
    {
        Some(2)
    } else if entry
        .aliases
        .iter()
        .any(|alias| alias.to_ascii_lowercase().starts_with(query))
    {
        Some(3)
    } else if bare_name.contains(query) {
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

    fn sample_skills() -> Vec<SlashSkill> {
        vec![
            SlashSkill {
                id: "s1".into(),
                name: "impeccable".into(),
                description: "Design and polish UI surfaces".into(),
                prompt: "Use impeccable skill".into(),
                source: "claude".into(),
                skill_dir: None,
            },
            SlashSkill {
                id: "s2".into(),
                name: "git-sync".into(),
                description: "Sync local branch with GitHub".into(),
                prompt: "Sync git".into(),
                source: String::new(),
                skill_dir: None,
            },
        ]
    }

    #[test]
    fn empty_query_returns_all_builtins_and_skills_in_canonical_order() {
        let catalog = build_slash_catalog(&sample_skills());
        let commands = matching_commands(&catalog, "");
        let names: Vec<&str> = commands.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "/compact",
                "/fork",
                "/plan",
                "/research",
                "/chat",
                "/bypass",
                "/browser",
                "/files",
                "/export",
                "/review",
                "/check",
                "/secret",
                "/impeccable",
                "/git-sync",
            ]
        );
        // Built-ins act immediately; skills insert for editing.
        assert!(commands[..12].iter().all(|c| !c.inserts_for_editing));
        assert!(commands[12..].iter().all(|c| c.inserts_for_editing));
        assert_eq!(commands[12].tag, "claude");
        assert_eq!(commands[13].tag, "skill");

        assert_eq!(matching_commands(&catalog, "   "), commands);
        assert_eq!(matching_commands(&catalog, "/"), commands);
    }

    #[test]
    fn case_insensitive_name_and_alias_matching() {
        let catalog = build_slash_catalog(&sample_skills());

        let rev = matching_commands(&catalog, "REV");
        assert_eq!(rev.len(), 1);
        assert_eq!(rev[0].id, SlashCommandId::Review);

        let diff_alias = matching_commands(&catalog, "diff");
        assert_eq!(diff_alias[0].id, SlashCommandId::Review);

        let skill = matching_commands(&catalog, "/IMPECC");
        assert_eq!(skill.len(), 1);
        assert_eq!(skill[0].name, "/impeccable");
    }

    #[test]
    fn ordering_prefers_exact_then_name_prefix_then_alias_prefix_then_name_substring() {
        let mut skills = sample_skills();
        skills.push(SlashSkill {
            id: "s3".into(),
            name: "sync".into(),
            description: "Sync workspace".into(),
            prompt: "Sync".into(),
            source: "workspace".into(),
            skill_dir: None,
        });
        let catalog = build_slash_catalog(&skills);

        // "s": /secret and /sync (name prefix) must beat alias prefixes (summarize/split/save) and /bypass (name substring).
        let s_results = matching_commands(&catalog, "s");
        assert_eq!([&*s_results[0].name, &*s_results[1].name], ["/secret", "/sync"]);
        let bypass_pos = s_results
            .iter()
            .position(|c| c.id == SlashCommandId::Bypass)
            .expect("bypass matches by substring");
        let compact_pos = s_results
            .iter()
            .position(|c| c.id == SlashCommandId::Compact)
            .expect("compact matches by alias 'summarize'");
        assert!(compact_pos < bypass_pos);

        // "p": /plan (name prefix) ahead of /browser (alias "preview") ahead of /compact (substring).
        let p_results = matching_commands(&catalog, "p");
        assert_eq!(p_results[0].id, SlashCommandId::Plan);
        let browser_pos = p_results
            .iter()
            .position(|c| c.id == SlashCommandId::Browser)
            .unwrap();
        let compact_p_pos = p_results
            .iter()
            .position(|c| c.id == SlashCommandId::Compact)
            .unwrap();
        assert!(browser_pos < compact_p_pos);

        assert!(matching_commands(&catalog, "zzzz").is_empty());
        assert!(matching_commands(&catalog, "//").is_empty());
    }

    #[test]
    fn user_review_skill_overrides_builtin_review_in_catalog_and_submit() {
        let mut skills = sample_skills();
        skills.push(SlashSkill {
            id: "user-review".into(),
            name: "review".into(),
            description: "Custom team review checklist".into(),
            prompt: "Run custom checklist".into(),
            source: "workspace".into(),
            skill_dir: None,
        });

        let catalog = build_slash_catalog(&skills);
        let review_entries: Vec<&SlashCommandEntry> = catalog
            .iter()
            .filter(|c| c.name.eq_ignore_ascii_case("/review"))
            .collect();
        assert_eq!(review_entries.len(), 1);
        assert!(matches!(
            review_entries[0].id,
            SlashCommandId::Skill { ref name, .. } if name == "review"
        ));
        assert!(review_entries[0].inserts_for_editing);
        assert!(!catalog.iter().any(|c| c.id == SlashCommandId::Review));

        // Submit-time resolution must not intercept `/review` when a user skill named `review` exists.
        assert_eq!(resolve_typed_builtin_slash("/review", &skills), None);
        assert_eq!(
            resolve_typed_builtin_slash("/review", &sample_skills()),
            Some(SlashCommandId::Review)
        );
        assert_eq!(
            resolve_typed_builtin_slash("/plan", &skills),
            Some(SlashCommandId::Plan)
        );
    }

    #[test]
    fn double_slash_and_aliases_never_resolve_as_builtin() {
        let skills = sample_skills();
        assert_eq!(resolve_typed_builtin_slash("//bypass", &skills), None);
        assert_eq!(resolve_typed_builtin_slash("///plan", &skills), None);
        assert_eq!(resolve_typed_builtin_slash("  //bypass  ", &skills), None);
        assert_eq!(resolve_typed_builtin_slash("/auto", &skills), None);
        assert_eq!(resolve_typed_builtin_slash("/permissions", &skills), None);
        assert_eq!(resolve_typed_builtin_slash("/bypassLater", &skills), None);
        assert_eq!(resolve_typed_builtin_slash("/bypass now", &skills), None);
        assert_eq!(
            resolve_typed_builtin_slash("  /BYPASS  ", &skills),
            Some(SlashCommandId::Bypass)
        );
    }

    #[test]
    fn unknown_single_slash_command_is_blocked_while_skills_and_args_send() {
        let skills = sample_skills();

        assert_eq!(
            resolve_typed_slash("/s", &skills),
            TypedSlashResolution::UnknownCommand("/s".into())
        );
        assert_eq!(
            resolve_typed_slash("  /unknown-cmd  ", &skills),
            TypedSlashResolution::UnknownCommand("/unknown-cmd".into())
        );
        // Exact alias is not a built-in name or skill, so submitting it directly is blocked.
        assert_eq!(
            resolve_typed_slash("/auto", &skills),
            TypedSlashResolution::UnknownCommand("/auto".into())
        );

        // Built-ins resolve to Builtin.
        assert_eq!(
            resolve_typed_slash("/bypass", &skills),
            TypedSlashResolution::Builtin(SlashCommandId::Bypass)
        );

        // Known skills, slash tokens with trailing text, paths, and double slashes send as prompt.
        assert_eq!(
            resolve_typed_slash("/impeccable", &skills),
            TypedSlashResolution::SendAsPrompt
        );
        assert_eq!(
            resolve_typed_slash("/impeccable polish header", &skills),
            TypedSlashResolution::SendAsPrompt
        );
        assert_eq!(
            resolve_typed_slash("/s tell me about slash commands", &skills),
            TypedSlashResolution::SendAsPrompt
        );
        assert_eq!(
            resolve_typed_slash("/src/main.rs", &skills),
            TypedSlashResolution::SendAsPrompt
        );
        assert_eq!(
            resolve_typed_slash("//bypass", &skills),
            TypedSlashResolution::SendAsPrompt
        );
        assert_eq!(
            resolve_typed_slash("hello", &skills),
            TypedSlashResolution::SendAsPrompt
        );
    }

    #[test]
    fn unknown_single_slash_confirms_on_second_enter_and_resets_on_change() {
        let skills = sample_skills();
        let TypedSlashResolution::UnknownCommand(cmd) = resolve_typed_slash("/etc", &skills) else {
            panic!("expected /etc to classify as UnknownCommand");
        };
        assert_eq!(cmd, "/etc");

        // First Enter warns and arms confirmation for this exact draft.
        let first = decide_unknown_slash_submit("/etc", &cmd, None);
        let UnknownSlashSubmitDecision::WarnAndArm {
            armed_draft,
            notice,
        } = first
        else {
            panic!("expected first Enter to warn and arm");
        };
        assert_eq!(armed_draft, "/etc");
        assert_eq!(
            notice,
            "Unknown command /etc. Press Enter again to send it as text."
        );

        // Second Enter with the exact same unchanged draft sends as prompt text.
        assert_eq!(
            decide_unknown_slash_submit("/etc", &cmd, Some(&armed_draft)),
            UnknownSlashSubmitDecision::SendAsText
        );

        // Any edit (different token or whitespace edit) re-arms instead of sending.
        assert!(matches!(
            decide_unknown_slash_submit("/etc ", &cmd, Some(&armed_draft)),
            UnknownSlashSubmitDecision::WarnAndArm { .. }
        ));
        assert!(matches!(
            decide_unknown_slash_submit("/tmp", "/tmp", Some(&armed_draft)),
            UnknownSlashSubmitDecision::WarnAndArm { .. }
        ));
        // Clearing armed state on edit requires confirmation again even if re-typed identically.
        assert!(matches!(
            decide_unknown_slash_submit("/etc", &cmd, None),
            UnknownSlashSubmitDecision::WarnAndArm { .. }
        ));
    }

    #[test]
    fn navigation_wraps_in_both_directions_and_handles_bounds_safely() {
        assert_eq!(move_selection(0, 1, 0), 0);
        assert_eq!(move_selection(0, -1, 0), 0);
        assert_eq!(move_selection(0, 1, 1), 0);
        assert_eq!(move_selection(0, 1, 6), 1);
        assert_eq!(move_selection(5, 1, 6), 0);
        assert_eq!(move_selection(0, -1, 6), 5);
        assert_eq!(move_selection(10, 0, 3), 2);
        assert!(move_selection(usize::MAX, i32::MAX, 6) < 6);
        assert!(move_selection(0, i32::MIN, 6) < 6);
    }
    #[test]
    fn user_research_skill_overrides_builtin_research() {
        let mut skills = sample_skills();
        assert_eq!(
            resolve_typed_builtin_slash("/research", &skills),
            Some(SlashCommandId::Research)
        );
        skills.push(SlashSkill {
            id: "user-research".into(),
            name: "research".into(),
            description: "My own research".into(),
            prompt: "Research".into(),
            source: "workspace".into(),
            skill_dir: None,
        });
        assert_eq!(resolve_typed_builtin_slash("/research", &skills), None);
        assert!(!build_slash_catalog(&skills).iter().any(|c| c.id == SlashCommandId::Research));
    }
}
