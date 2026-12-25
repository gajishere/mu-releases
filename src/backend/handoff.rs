//! Instant mid-session Project Lead context handoff, prior-model provenance tracking,
//! bounded provider log path resolution, and `mu-ctl transcript` response building.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::backend::{gemini, pi_google, uses_pi_extension};
use crate::config::{HarnessEngine, MuConfig};
use crate::model::{
    AgentNode, AgentRoleKind, ChecklistStatus, FlightEntry, LeadBackend, Provider, Session,
    SessionMemory, ToolCallEntry, is_delegated_worker_id,
};

pub const HANDOFF_TRANSCRIPT_CHAR_BUDGET: usize = 22_000;
const DETAIL_TAIL_TURNS: usize = 6;
const DETAIL_TURN_MAX_CHARS: usize = 2_800;
const COMPACT_TURN_MAX_CHARS: usize = 350;
const COMPACT_BUDGET_FLOOR: usize = 200;
const TOOLS_LINE_MAX_CHARS: usize = 400;
const TOOLS_LINE_MAX_ITEMS: usize = 10;
const MAX_PRIOR_PROVIDERS: usize = 4;
const MAX_CHECKLIST_ITEMS: usize = 20;
const CODEX_MAX_DAY_DIRS: usize = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandoffMode {
    Full,
    Delta,
}

impl HandoffMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            HandoffMode::Full => "full",
            HandoffMode::Delta => "delta",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriorProviderRef {
    pub backend: LeadBackend,
    pub provider: Provider,
    pub model_display_name: String,
    pub model_id: String,
    pub conversation_id: Option<String>,
    pub log_path: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct SwitchHandoffPlan {
    pub mode: HandoffMode,
    pub session_id: String,
    pub session_title: String,
    pub working_dir: String,
    pub branch: String,
    pub to_backend: LeadBackend,
    pub to_model_display_name: String,
    pub prior_providers: Vec<PriorProviderRef>,
    pub missed_turn_count: usize,
    pub total_turn_count: usize,
    pub first_included_turn_index: Option<usize>,
    pub last_included_turn_index: Option<usize>,
    pub omitted_earlier_turns: usize,
    pub checklist_block: String,
    pub transcript_block: String,
    pub notice_text: String,
}

/// Resolves the concrete backend that will execute `node`, mirroring `run_stage_dispatch`.
pub fn resolve_lead_backend(node: &AgentNode, config: &MuConfig) -> LeadBackend {
    if uses_pi_extension(node, config) {
        LeadBackend::Pi
    } else {
        resolve_lead_backend_for_provider(node.model.provider, config)
    }
}

/// Resolves the native (non-Pi) backend for `provider`, mirroring `run_stage_dispatch`.
pub fn resolve_lead_backend_for_provider(provider: Provider, config: &MuConfig) -> LeadBackend {
    match provider {
        Provider::Anthropic => LeadBackend::Claude,
        Provider::OpenAI => LeadBackend::Codex,
        Provider::Google => {
            if gemini::is_agy_binary(config.providers.gemini_bin.trim()) {
                LeadBackend::Agy
            } else {
                LeadBackend::GeminiCli
            }
        }
        Provider::XAi => LeadBackend::Grok,
    }
}

/// Infers a turn's backend for legacy sessions saved before watermark tracking.
fn infer_legacy_backend(provider: Provider, memory: &SessionMemory, config: &MuConfig) -> LeadBackend {
    let native_match = match provider {
        Provider::Anthropic => memory
            .conversation_id_for_backend(LeadBackend::Claude)
            .map(|_| LeadBackend::Claude),
        Provider::OpenAI => memory
            .conversation_id_for_backend(LeadBackend::Codex)
            .map(|_| LeadBackend::Codex),
        Provider::Google => memory
            .conversation_id_for_backend(LeadBackend::Agy)
            .map(|_| LeadBackend::Agy),
        Provider::XAi => Some(LeadBackend::Grok),
    };
    if let Some(b) = native_match {
        return b;
    }
    if memory.conversation_id_for_backend(LeadBackend::Pi).is_some() {
        return LeadBackend::Pi;
    }
    match config.providers.engine {
        HarnessEngine::PiTokenEfficient => match provider {
            Provider::OpenAI => LeadBackend::Pi,
            Provider::XAi => LeadBackend::Grok,
            Provider::Anthropic => {
                if config.providers.claude_use_native_cli
                    && !config.providers.claude_bin.trim().is_empty()
                {
                    LeadBackend::Claude
                } else {
                    LeadBackend::Pi
                }
            }
            Provider::Google => {
                if pi_google::google_route(config) == pi_google::GoogleRoute::Agy {
                    resolve_lead_backend_for_provider(Provider::Google, config)
                } else {
                    LeadBackend::Pi
                }
            }
        },
        HarnessEngine::NativeClis => resolve_lead_backend_for_provider(provider, config),
    }
}

fn is_substantive_lead_turn(entry: &FlightEntry) -> bool {
    matches!(
        entry,
        FlightEntry::AgentTurn {
            id,
            kind: AgentRoleKind::Lead,
            body,
            tools,
            ..
        } if !is_delegated_worker_id(id) && (!body.trim().is_empty() || !tools.is_empty())
    )
}

/// Still waiting in Mu's queue: it runs later on its own, so it is never context for this turn.
fn is_waiting_prompt(entry: &FlightEntry) -> bool {
    matches!(entry, FlightEntry::Prompt { badge, .. } if badge.as_deref() == Some("Queued"))
}

/// Something the Lead must be told if it lies past what its conversation has completed: a turn
/// another model handled, or a user message whose run ended before it was answered. A run stopped
/// while still thinking may have killed the CLI before it saved the message.
fn needs_catch_up(entry: &FlightEntry) -> bool {
    is_substantive_lead_turn(entry)
        || matches!(entry, FlightEntry::Prompt { text, .. } if !text.trim().is_empty())
            && !is_waiting_prompt(entry)
}

/// Shared filter between `plan_lead_switch_handoff` and `build_transcript_response` so
/// 0-based visible turn `#index` values match 1-to-1.
pub fn is_visible_transcript_entry(entry: &FlightEntry) -> bool {
    match entry {
        FlightEntry::Prompt { text, .. } => !text.trim().is_empty(),
        FlightEntry::AgentTurn {
            id, body, tools, ..
        } => !is_delegated_worker_id(id) && (!body.trim().is_empty() || !tools.is_empty()),
        FlightEntry::SystemNote {
            text,
            is_error: false,
        } => text.starts_with("Context compacted") || text.starts_with("Auto-compacted"),
        _ => false,
    }
}

fn resolve_prior_end(entries: &[FlightEntry], current_prompt_id: Option<&str>) -> usize {
    if let Some(pid) = current_prompt_id.filter(|s| !s.is_empty()) {
        if let Some(idx) = entries
            .iter()
            .rposition(|e| matches!(e, FlightEntry::Prompt { id, .. } if id == pid))
        {
            return idx;
        }
    }
    if let Some(FlightEntry::Prompt { badge, .. }) = entries.last() {
        if badge.as_deref() == Some("Queued") {
            let mut end = entries.len();
            while end > 0 {
                match &entries[end - 1] {
                    FlightEntry::Prompt { badge, .. } if badge.as_deref() == Some("Queued") => {
                        end -= 1;
                    }
                    _ => break,
                }
            }
            return end;
        }
        return entries.len() - 1;
    }
    entries.len()
}

fn truncate_chars(s: &str, max_chars: usize) -> (String, bool) {
    let mut chars = s.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        (head, true)
    } else {
        (head, false)
    }
}

pub(crate) fn strip_mu_delegate_blocks(text: &str) -> String {
    let normalized = if text.contains("```mu_") {
        text.replace("```mu_delegate", "\n```mu_delegate")
            .replace("```mu_research_plan", "\n```mu_research_plan")
    } else {
        text.to_string()
    };
    let mut out = String::with_capacity(normalized.len());
    let mut in_delegate = false;
    let mut fence_len = 0usize;

    for line in normalized.lines() {
        let trimmed = line.trim_start();
        if !in_delegate {
            let ticks = trimmed.bytes().take_while(|&b| b == b'`').count();
            let lang = trimmed[ticks..].trim();
            let plan = lang.eq_ignore_ascii_case("mu_research_plan");
            if ticks >= 3 && (plan || lang.eq_ignore_ascii_case("mu_delegate")) {
                in_delegate = true;
                fence_len = ticks;
                if !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
                out.push_str(if plan { "[research plan proposed]" } else { "[delegated to workers]" });
                continue;
            }
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(line);
        } else {
            let ticks = trimmed.bytes().take_while(|&b| b == b'`').count();
            if ticks >= fence_len && trimmed[ticks..].trim().is_empty() {
                in_delegate = false;
            }
        }
    }
    out
}

fn collapse_excess_newlines(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut nl_run = 0usize;
    for ch in s.chars() {
        if ch == '\r' {
            continue;
        }
        if ch == '\n' {
            nl_run += 1;
            if nl_run <= 2 {
                out.push('\n');
            }
        } else {
            nl_run = 0;
            out.push(ch);
        }
    }
    out.trim().to_string()
}

fn collapse_whitespace_single_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn format_tools_line(tools: &[ToolCallEntry]) -> String {
    if tools.is_empty() {
        return String::new();
    }
    let mut seen = HashSet::new();
    let mut parts = Vec::new();
    let mut total_chars = 0usize;
    for t in tools {
        let item = if t.added > 0 || t.removed > 0 {
            if t.target.trim().is_empty() {
                format!("{} (+{}/-{})", t.verb, t.added, t.removed)
            } else {
                format!("{} {} (+{}/-{})", t.verb, t.target.trim(), t.added, t.removed)
            }
        } else if !t.target.trim().is_empty() {
            format!("{} {}", t.verb, t.target.trim())
        } else {
            t.verb.clone()
        };
        if item.trim().is_empty() || !seen.insert(item.clone()) {
            continue;
        }
        let add_len = item.chars().count() + if parts.is_empty() { 0 } else { 2 };
        if !parts.is_empty() && total_chars + add_len > TOOLS_LINE_MAX_CHARS {
            break;
        }
        let item = if parts.is_empty() && add_len > TOOLS_LINE_MAX_CHARS {
            let (cut, _) = truncate_chars(&item, TOOLS_LINE_MAX_CHARS.saturating_sub(3));
            format!("{cut}...")
        } else {
            item
        };
        total_chars += item.chars().count() + if parts.is_empty() { 0 } else { 2 };
        parts.push(item);
        if parts.len() >= TOOLS_LINE_MAX_ITEMS {
            break;
        }
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("[Tools: {}]", parts.join(", "))
    }
}

fn turn_heading(global_idx: usize, entry: &FlightEntry) -> String {
    match entry {
        FlightEntry::Prompt { .. } => format!("### Turn #{global_idx} · User"),
        FlightEntry::AgentTurn { role, model, .. } => {
            format!("### Turn #{global_idx} · {role} ({})", model.display_name)
        }
        FlightEntry::SystemNote { .. } => format!("### Turn #{global_idx} · Compacted Summary"),
    }
}

fn format_detailed_turn(global_idx: usize, entry: &FlightEntry) -> String {
    let heading = turn_heading(global_idx, entry);
    match entry {
        FlightEntry::Prompt { text, .. } => {
            let cleaned = collapse_excess_newlines(text);
            let (body, truncated) = truncate_chars(&cleaned, DETAIL_TURN_MAX_CHARS);
            if truncated {
                format!("{heading}\n{body}\n...[truncated]")
            } else {
                format!("{heading}\n{body}")
            }
        }
        FlightEntry::AgentTurn { body, tools, .. } => {
            let mut out = heading;
            let stripped = strip_mu_delegate_blocks(body);
            let cleaned = collapse_excess_newlines(&stripped);
            if !cleaned.is_empty() {
                let (part, truncated) = truncate_chars(&cleaned, DETAIL_TURN_MAX_CHARS);
                out.push('\n');
                out.push_str(&part);
                if truncated {
                    out.push_str("\n...[truncated]");
                }
            }
            let tools_line = format_tools_line(tools);
            if !tools_line.is_empty() {
                out.push('\n');
                out.push_str(&tools_line);
            }
            out
        }
        FlightEntry::SystemNote { text, .. } => {
            let cleaned = collapse_excess_newlines(text);
            let (body, truncated) = truncate_chars(&cleaned, DETAIL_TURN_MAX_CHARS);
            if truncated {
                format!("{heading}\n{body}\n...[truncated]")
            } else {
                format!("{heading}\n{body}")
            }
        }
    }
}

fn format_compact_turn(global_idx: usize, entry: &FlightEntry) -> String {
    let heading = turn_heading(global_idx, entry);
    match entry {
        FlightEntry::Prompt { text, .. } => {
            let single = collapse_whitespace_single_line(text);
            let (snippet, truncated) = truncate_chars(&single, COMPACT_TURN_MAX_CHARS);
            if truncated {
                format!("{heading}: {snippet}...")
            } else {
                format!("{heading}: {snippet}")
            }
        }
        FlightEntry::AgentTurn { body, tools, .. } => {
            let stripped = strip_mu_delegate_blocks(body);
            let single = collapse_whitespace_single_line(&stripped);
            let (snippet, truncated) = truncate_chars(&single, COMPACT_TURN_MAX_CHARS);
            let mut line = heading;
            if !snippet.is_empty() {
                line.push_str(": ");
                line.push_str(&snippet);
                if truncated {
                    line.push_str("...");
                }
            }
            if !tools.is_empty() {
                let noun = if tools.len() == 1 { "tool" } else { "tools" };
                line.push_str(&format!(" [{} {noun}]", tools.len()));
            }
            line
        }
        FlightEntry::SystemNote { text, .. } => {
            let single = collapse_whitespace_single_line(text);
            let (snippet, truncated) = truncate_chars(&single, COMPACT_TURN_MAX_CHARS);
            if truncated {
                format!("{heading}: {snippet}...")
            } else {
                format!("{heading}: {snippet}")
            }
        }
    }
}

fn build_checklist_block(sess: &Session) -> String {
    if sess.checklist.is_empty() {
        return String::new();
    }
    let mut lines = Vec::new();
    for item in sess.checklist.iter().take(MAX_CHECKLIST_ITEMS) {
        let status = match item.status {
            ChecklistStatus::Done => "done",
            ChecklistStatus::InProgress => "in_progress",
            ChecklistStatus::Pending => "pending",
            ChecklistStatus::Failed => "failed",
        };
        lines.push(format!("- [{status}] {}", item.title.trim()));
    }
    lines.join("\n")
}

/// Pure, zero-disk-I/O planner safe to call directly on the GPUI UI thread.
pub fn plan_lead_switch_handoff(
    sess: &Session,
    lead: &AgentNode,
    config: &MuConfig,
    current_prompt_id: Option<&str>,
) -> Option<SwitchHandoffPlan> {
    let prior_end = resolve_prior_end(&sess.entries, current_prompt_id);
    let floor = sess.memory.context_floor.min(prior_end);

    let current_backend = resolve_lead_backend(lead, config);
    let current_key = sess.memory.conversation_key_for_backend(current_backend);

    let (missed_start, mode) = match current_key {
        None => (floor, HandoffMode::Full),
        Some(key) => {
            if let Some(w) = sess.memory.seen_entries_for(&key) {
                let start = w.clamp(floor, prior_end);
                (start, HandoffMode::Delta)
            } else {
                // Legacy session saved before watermark tracking.
                let last_same = (floor..prior_end).rev().find(|&idx| match &sess.entries[idx] {
                    FlightEntry::AgentTurn {
                        id,
                        kind: AgentRoleKind::Lead,
                        model,
                        body,
                        tools,
                        ..
                    } if !is_delegated_worker_id(id)
                        && (!body.trim().is_empty() || !tools.is_empty()) =>
                    {
                        infer_legacy_backend(model.provider, &sess.memory, config)
                            == current_backend
                    }
                    _ => false,
                });
                match last_same {
                    Some(idx) => {
                        (idx + 1, HandoffMode::Delta)
                    }
                    None => (floor, HandoffMode::Full),
                }
            }
        }
    };

    if !sess.entries[missed_start..prior_end]
        .iter()
        .any(needs_catch_up)
    {
        return None;
    }

    // Collect prior providers (most recent first, deduped, max 4).
    let mut prior_providers: Vec<PriorProviderRef> = Vec::new();
    let mut seen_providers: HashSet<(LeadBackend, Option<String>, String)> = HashSet::new();
    let mut push_prior = |backend: LeadBackend,
                          provider: Provider,
                          model_display_name: String,
                          model_id: String,
                          conversation_id: Option<String>| {
        if prior_providers.len() >= MAX_PRIOR_PROVIDERS {
            return;
        }
        let cid = conversation_id.filter(|s| !s.is_empty());
        let dedup_key = (backend, cid.clone(), model_display_name.clone());
        if seen_providers.insert(dedup_key) {
            prior_providers.push(PriorProviderRef {
                backend,
                provider,
                model_display_name,
                model_id,
                conversation_id: cid,
                log_path: None,
            });
        }
    };

    if let Some(last) = sess.memory.last_lead_turn.as_ref() {
        if last.entry_watermark > missed_start {
            push_prior(
                last.backend,
                last.provider,
                last.model_display_name.clone(),
                last.model_id.clone(),
                last.conversation_id.clone(),
            );
        }
    }

    for entry in sess.entries[missed_start..prior_end].iter().rev() {
        if let FlightEntry::AgentTurn {
            id,
            kind: AgentRoleKind::Lead,
            model,
            body,
            tools,
            ..
        } = entry
        {
            if !is_delegated_worker_id(id) && (!body.trim().is_empty() || !tools.is_empty()) {
                let b = infer_legacy_backend(model.provider, &sess.memory, config);
                let cid = sess
                    .memory
                    .conversation_id_for_backend(b)
                    .map(str::to_string);
                push_prior(
                    b,
                    model.provider,
                    model.display_name.clone(),
                    model.cli_model_id.clone(),
                    cid,
                );
            }
        }
    }

    // Count global 0-based visible turns across `..prior_end` so `#index` matches `mu-ctl transcript`.
    let mut total_turn_count = 0usize;
    let mut missed_visible: Vec<(usize, &FlightEntry)> = Vec::new();
    for (entry_idx, entry) in sess.entries[..prior_end].iter().enumerate() {
        if is_visible_transcript_entry(entry) {
            let global_turn_idx = total_turn_count;
            total_turn_count += 1;
            if entry_idx >= missed_start && !is_waiting_prompt(entry) {
                missed_visible.push((global_turn_idx, entry));
            }
        }
    }

    let missed_turn_count = missed_visible.len();
    let split = missed_visible.len().saturating_sub(DETAIL_TAIL_TURNS);
    let (older, recent) = missed_visible.split_at(split);

    let mut used_chars = 0usize;
    let mut detail_rendered: Vec<(usize, String)> = Vec::with_capacity(recent.len());
    for &(gidx, entry) in recent {
        let block = format_detailed_turn(gidx, entry);
        let sep = if detail_rendered.is_empty() { 0 } else { 2 };
        used_chars += sep + block.chars().count();
        detail_rendered.push((gidx, block));
    }

    let mut compact_rev: Vec<(usize, String)> = Vec::new();
    for &(gidx, entry) in older.iter().rev() {
        let remaining = HANDOFF_TRANSCRIPT_CHAR_BUDGET.saturating_sub(used_chars);
        if remaining <= COMPACT_BUDGET_FLOOR {
            break;
        }
        let line = format_compact_turn(gidx, entry);
        let need = 2 + line.chars().count();
        if need > remaining {
            break;
        }
        used_chars += need;
        compact_rev.push((gidx, line));
    }
    let omitted_earlier_turns = older.len().saturating_sub(compact_rev.len());
    compact_rev.reverse();

    let mut included_sections: Vec<String> =
        Vec::with_capacity(compact_rev.len() + detail_rendered.len());
    let mut first_included_turn_index: Option<usize> = None;
    let mut last_included_turn_index: Option<usize> = None;

    for (gidx, block) in compact_rev.into_iter().chain(detail_rendered.into_iter()) {
        if first_included_turn_index.is_none() {
            first_included_turn_index = Some(gidx);
        }
        last_included_turn_index = Some(gidx);
        included_sections.push(block);
    }

    let transcript_block = included_sections.join("\n\n");
    let checklist_block = build_checklist_block(sess);
    let to_model_display_name = lead.model.display_name.clone();
    let turn_word = if missed_turn_count == 1 { "turn" } else { "turns" };
    let notice_text = match mode {
        HandoffMode::Full => {
            if let Some(prev) = prior_providers
                .first()
                .filter(|p| p.model_display_name != to_model_display_name || p.backend != current_backend)
            {
                format!(
                    "Carried over context from {} to {} ({missed_turn_count} prior {turn_word}).",
                    prev.model_display_name, to_model_display_name
                )
            } else {
                format!(
                    "Attached {missed_turn_count} prior {turn_word} of context for {to_model_display_name}."
                )
            }
        }
        HandoffMode::Delta => {
            match prior_providers
                .iter()
                .find(|p| p.model_display_name != to_model_display_name)
            {
                Some(from) => format!(
                    "Caught up {to_model_display_name} on {missed_turn_count} {turn_word} from {}.",
                    from.model_display_name
                ),
                None => format!(
                    "Resent {missed_turn_count} earlier {turn_word} that {to_model_display_name} may not have received."
                ),
            }
        }
    };

    Some(SwitchHandoffPlan {
        mode,
        session_id: sess.id.clone(),
        session_title: sess.title.clone(),
        working_dir: sess.working_dir.clone(),
        branch: sess.branch.clone(),
        to_backend: current_backend,
        to_model_display_name,
        prior_providers,
        missed_turn_count,
        total_turn_count,
        first_included_turn_index,
        last_included_turn_index,
        omitted_earlier_turns,
        checklist_block,
        transcript_block,
        notice_text,
    })
}

fn is_safe_conversation_id(cid: &str) -> bool {
    !cid.is_empty()
        && !cid.contains('/')
        && !cid.contains('\\')
        && !cid.contains("..")
        && !cid.contains('\0')
}

/// Encodes a working directory into Claude CLI's project folder name by mapping every char
/// other than ASCII alphanumeric or `-` to `-` (e.g. `C:\My Code\mu` -> `C--My-Code-mu`).
pub fn encode_claude_project_dir(working_dir: &Path) -> String {
    working_dir
        .to_string_lossy()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect()
}

/// Resolves a provider's local transcript/session path inside the current user's home directory.
/// Always returns `None` for `Pi` (protected Mu config dir) and `GeminiCli`.
pub fn resolve_provider_log_path(
    backend: LeadBackend,
    conversation_id: &str,
    working_dir: &Path,
) -> Option<PathBuf> {
    let home = directories::BaseDirs::new().map(|b| b.home_dir().to_path_buf())?;
    resolve_provider_log_path_in_home(&home, backend, conversation_id, working_dir)
}

/// Hermetic variant of [`resolve_provider_log_path`] taking an explicit `home` directory.
pub fn resolve_provider_log_path_in_home(
    home: &Path,
    backend: LeadBackend,
    conversation_id: &str,
    working_dir: &Path,
) -> Option<PathBuf> {
    if !is_safe_conversation_id(conversation_id) {
        return None;
    }
    match backend {
        LeadBackend::Agy => {
            let brain_dir = home
                .join(".gemini")
                .join("antigravity-cli")
                .join("brain")
                .join(conversation_id);
            let transcript = brain_dir
                .join(".system_generated")
                .join("logs")
                .join("transcript.jsonl");
            if transcript.is_file() {
                Some(transcript)
            } else if brain_dir.is_dir() {
                Some(brain_dir)
            } else {
                None
            }
        }
        LeadBackend::Claude => {
            let projects_dir = home.join(".claude").join("projects");
            let filename = format!("{conversation_id}.jsonl");
            if !working_dir.as_os_str().is_empty() {
                let encoded = encode_claude_project_dir(working_dir);
                let direct = projects_dir.join(encoded).join(&filename);
                if direct.is_file() {
                    return Some(direct);
                }
            }
            let rd = std::fs::read_dir(&projects_dir).ok()?;
            for entry in rd.flatten() {
                let sub = entry.path();
                if sub.is_dir() {
                    let candidate = sub.join(&filename);
                    if candidate.is_file() {
                        return Some(candidate);
                    }
                }
            }
            None
        }
        LeadBackend::Codex => {
            let sessions_root = home.join(".codex").join("sessions");
            find_codex_session_file(&sessions_root, conversation_id)
        }
        LeadBackend::Pi | LeadBackend::GeminiCli | LeadBackend::Grok => None,
    }
}

fn read_dir_names_desc(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut dirs: Vec<(String, PathBuf)> = rd
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if !p.is_dir() {
                return None;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            Some((name, p))
        })
        .collect();
    dirs.sort_by(|a, b| b.0.cmp(&a.0));
    dirs.into_iter().map(|(_, p)| p).collect()
}

fn find_codex_session_file(sessions_root: &Path, conversation_id: &str) -> Option<PathBuf> {
    let mut scanned_days = 0usize;
    for year_dir in read_dir_names_desc(sessions_root) {
        for month_dir in read_dir_names_desc(&year_dir) {
            for day_dir in read_dir_names_desc(&month_dir) {
                scanned_days += 1;
                if scanned_days > CODEX_MAX_DAY_DIRS {
                    return None;
                }
                let Ok(rd) = std::fs::read_dir(&day_dir) else {
                    continue;
                };
                let mut files: Vec<(String, PathBuf)> = rd
                    .flatten()
                    .filter_map(|e| {
                        let p = e.path();
                        if !p.is_file() {
                            return None;
                        }
                        let name = e.file_name().to_string_lossy().into_owned();
                        if name.contains(conversation_id)
                            && (name.ends_with(".jsonl") || name.ends_with(".jsonl.zst"))
                        {
                            Some((name, p))
                        } else {
                            None
                        }
                    })
                    .collect();
                files.sort_by(|a, b| b.0.cmp(&a.0));
                if let Some((_, p)) = files.into_iter().next() {
                    return Some(p);
                }
            }
        }
    }
    None
}

/// Resolves provider log paths in place for all `PriorProviderRef` entries with a conversation ID.
/// Call off-thread via `spawn_blocking`, never on the UI thread.
pub fn resolve_plan_log_paths(plan: &mut SwitchHandoffPlan) {
    let wd = PathBuf::from(&plan.working_dir);
    for prior in &mut plan.prior_providers {
        if let Some(cid) = prior.conversation_id.as_deref() {
            prior.log_path = resolve_provider_log_path(prior.backend, cid, &wd);
        }
    }
}

/// Renders the `<mu_model_switch_context>` block injected before the current user message.
pub fn render_switch_handoff_prompt(
    plan: &SwitchHandoffPlan,
    mu_ctl_path: Option<&Path>,
) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "<mu_model_switch_context mode=\"{}\">\n",
        plan.mode.as_str()
    ));
    out.push_str(&format!(
        "Session: {} (id: {})\n",
        plan.session_title, plan.session_id
    ));
    if !plan.working_dir.trim().is_empty() {
        if !plan.branch.trim().is_empty() {
            out.push_str(&format!(
                "Workspace: {} (branch: {})\n",
                plan.working_dir, plan.branch
            ));
        } else {
            out.push_str(&format!("Workspace: {}\n", plan.working_dir));
        }
    }

    if let Some(prev) = plan.prior_providers.first().filter(|p| {
        p.backend != plan.to_backend || p.model_display_name != plan.to_model_display_name
    }) {
        let mut line = format!(
            "Switched Project Lead: {} ({}) -> {} ({})",
            prev.model_display_name,
            prev.backend.label(),
            plan.to_model_display_name,
            plan.to_backend.label()
        );
        if let Some(cid) = prev.conversation_id.as_deref() {
            line.push_str(&format!(" | prior session id: {cid}"));
        }
        if let Some(lp) = prev.log_path.as_deref() {
            line.push_str(&format!(" | log: {}", lp.display()));
        }
        out.push_str(&line);
        out.push('\n');

        if plan.prior_providers.len() > 1 {
            out.push_str("Earlier prior providers in this span:\n");
            for p in &plan.prior_providers[1..] {
                let mut extra = format!("- {} ({})", p.model_display_name, p.backend.label());
                if let Some(cid) = p.conversation_id.as_deref() {
                    extra.push_str(&format!(" | session id: {cid}"));
                }
                if let Some(lp) = p.log_path.as_deref() {
                    extra.push_str(&format!(" | log: {}", lp.display()));
                }
                out.push_str(&extra);
                out.push('\n');
            }
        }
    } else {
        out.push_str(&format!(
            "Project Lead: {} ({})\n",
            plan.to_model_display_name,
            plan.to_backend.label()
        ));
    }

    let range_str = match (plan.first_included_turn_index, plan.last_included_turn_index) {
        (Some(a), Some(b)) => format!("#{a}..#{b}"),
        _ => "none".into(),
    };
    match plan.mode {
        HandoffMode::Full => {
            if plan.omitted_earlier_turns > 0 {
                out.push_str(&format!(
                    "Coverage: partial — showing {} of {} missed turns ({range_str}); {} earlier turn(s) omitted for budget (total visible turns: {}).\n",
                    plan.missed_turn_count.saturating_sub(plan.omitted_earlier_turns),
                    plan.missed_turn_count,
                    plan.omitted_earlier_turns,
                    plan.total_turn_count
                ));
            } else {
                out.push_str(&format!(
                    "Coverage: full — all {} prior turn(s) included ({range_str}, total visible turns: {}).\n",
                    plan.missed_turn_count, plan.total_turn_count
                ));
            }
        }
        HandoffMode::Delta => {
            out.push_str(
                "You are resuming your own thread. Below are ONLY the turns since your last finished turn: those handled by other model(s), and user messages whose run was stopped or failed before you finished answering. You may not have received those messages; treat them as said by the user.\n",
            );
            if plan.omitted_earlier_turns > 0 {
                out.push_str(&format!(
                    "Coverage: partial delta — showing {} of {} missed turns ({range_str}); {} earlier missed turn(s) omitted for budget (total visible turns: {}).\n",
                    plan.missed_turn_count.saturating_sub(plan.omitted_earlier_turns),
                    plan.missed_turn_count,
                    plan.omitted_earlier_turns,
                    plan.total_turn_count
                ));
            } else {
                out.push_str(&format!(
                    "Coverage: complete delta — all {} missed turn(s) included ({range_str}, total visible turns: {}).\n",
                    plan.missed_turn_count, plan.total_turn_count
                ));
            }
        }
    }

    out.push_str(
        "Mu has already provided the chat context below; do NOT scan provider log directories (`~/.claude`, `~/.codex`, `~/.gemini`, `~/.pi`) to reconstruct history.\n",
    );

    if let Some(ctl) = mu_ctl_path {
        out.push_str(&format!(
            "To inspect full or older turns on demand, run: node \"{}\" --session {} transcript # allow-shell\n",
            ctl.display(),
            plan.session_id
        ));
        out.push_str(
            "Optional JSON params (`from`, `limit`, `max_chars`, `query`) can be passed via stdin `-` (recommended on Windows PowerShell) or as a JSON argument.\n",
        );
        if plan.omitted_earlier_turns > 0 {
            let omitted_end = plan.first_included_turn_index.unwrap_or(0);
            let omitted_from = omitted_end.saturating_sub(plan.omitted_earlier_turns);
            let hint_limit = plan.omitted_earlier_turns.min(50);
            if plan.omitted_earlier_turns > 50 {
                out.push_str(&format!(
                    "Omitted earlier slice: from={omitted_from}, limit={hint_limit} (first {hint_limit} of {} omitted turns).\n",
                    plan.omitted_earlier_turns
                ));
            } else {
                out.push_str(&format!(
                    "Omitted earlier slice: from={omitted_from}, limit={hint_limit}.\n"
                ));
            }
        }
    }

    if !plan.checklist_block.is_empty() {
        out.push_str("\n## Active Checklist\n");
        out.push_str(&plan.checklist_block);
        out.push('\n');
    }

    out.push_str("\n## Conversation History\n");
    out.push_str(&plan.transcript_block);
    out.push_str("\n</mu_model_switch_context>");
    out
}

/// Builds the JSON response for `mu-ctl transcript`.
/// Uses [`is_visible_transcript_entry`] so turn indices match `<mu_model_switch_context>` 1-to-1.
pub fn build_transcript_response(sess: &Session, params: &Value) -> Value {
    let limit = params
        .get("limit")
        .and_then(|v| v.as_u64())
        .map(|n| (n as usize).clamp(1, 50))
        .unwrap_or(20);
    let max_chars = params
        .get("max_chars")
        .and_then(|v| v.as_u64())
        .map(|n| (n as usize).clamp(200, 16_000))
        .unwrap_or(4_000);
    let include_tools = params
        .get("include_tools")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let include_tool_previews = params
        .get("include_tool_previews")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let query = params
        .get("query")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase());

    let visible: Vec<(usize, &FlightEntry)> = sess
        .entries
        .iter()
        .filter(|e| is_visible_transcript_entry(e))
        .enumerate()
        .collect();
    let total_turns = visible.len();

    let matched: Vec<(usize, &FlightEntry)> = match query.as_deref() {
        None => visible,
        Some(q) => visible
            .into_iter()
            .filter(|(_, entry)| match entry {
                FlightEntry::Prompt { text, .. } | FlightEntry::SystemNote { text, .. } => {
                    text.to_ascii_lowercase().contains(q)
                }
                FlightEntry::AgentTurn { body, tools, .. } => {
                    body.to_ascii_lowercase().contains(q)
                        || tools
                            .iter()
                            .any(|t| t.target.to_ascii_lowercase().contains(q))
                }
            })
            .collect(),
    };
    let matched_turns = matched.len();

    let from_param = params.get("from").and_then(|v| v.as_u64()).map(|n| n as usize);
    let slice: Vec<(usize, &FlightEntry)> = match from_param {
        Some(from) => {
            if query.is_some() {
                matched
                    .into_iter()
                    .filter(|(idx, _)| *idx >= from)
                    .take(limit)
                    .collect()
            } else {
                let start = from.min(matched_turns);
                matched.into_iter().skip(start).take(limit).collect()
            }
        }
        None => {
            if query.is_some() {
                matched.into_iter().take(limit).collect()
            } else {
                let start = matched_turns.saturating_sub(limit);
                matched.into_iter().skip(start).take(limit).collect()
            }
        }
    };

    let returned_from = slice.first().map(|(idx, _)| *idx).unwrap_or(0);
    let returned_count = slice.len();

    let turns: Vec<Value> = slice
        .into_iter()
        .map(|(idx, entry)| match entry {
            FlightEntry::Prompt { text, .. } => {
                let (t, truncated) = truncate_chars(text, max_chars);
                json!({
                    "index": idx,
                    "kind": "user",
                    "role": "User",
                    "text": t,
                    "truncated": truncated,
                })
            }
            FlightEntry::SystemNote { text, .. } => {
                let (t, truncated) = truncate_chars(text, max_chars);
                json!({
                    "index": idx,
                    "kind": "compaction",
                    "role": "System",
                    "text": t,
                    "truncated": truncated,
                })
            }
            FlightEntry::AgentTurn {
                role,
                model,
                body,
                tools,
                ..
            } => {
                let (t, truncated) = truncate_chars(body, max_chars);
                let mut obj = json!({
                    "index": idx,
                    "kind": "agent",
                    "role": role,
                    "model": model.display_name,
                    "provider": model.provider.label(),
                    "text": t,
                    "truncated": truncated,
                });
                if include_tools {
                    let tool_json: Vec<Value> = tools
                        .iter()
                        .map(|tc| {
                            if include_tool_previews {
                                json!({
                                    "verb": tc.verb,
                                    "target": tc.target,
                                    "added": tc.added,
                                    "removed": tc.removed,
                                    "preview": tc.lines,
                                })
                            } else {
                                json!({
                                    "verb": tc.verb,
                                    "target": tc.target,
                                    "added": tc.added,
                                    "removed": tc.removed,
                                })
                            }
                        })
                        .collect();
                    obj["tools"] = Value::Array(tool_json);
                }
                obj
            }
        })
        .collect();

    let wd = PathBuf::from(&sess.working_dir);
    let mut providers = Vec::new();
    for backend in [
        LeadBackend::Pi,
        LeadBackend::Claude,
        LeadBackend::Codex,
        LeadBackend::Agy,
    ] {
        if let Some(sid) = sess.memory.conversation_id_for_backend(backend) {
            let log_path = if backend == LeadBackend::Pi {
                None
            } else {
                resolve_provider_log_path(backend, sid, &wd)
                    .map(|p| p.to_string_lossy().into_owned())
            };
            providers.push(json!({
                "backend": backend,
                "label": backend.label(),
                "session_id": sid,
                "log_path": log_path,
            }));
        }
    }

    let checklist: Vec<Value> = sess
        .checklist
        .iter()
        .map(|item| {
            let status = match item.status {
                ChecklistStatus::Done => "done",
                ChecklistStatus::InProgress => "in_progress",
                ChecklistStatus::Pending => "pending",
                ChecklistStatus::Failed => "failed",
            };
            json!({
                "title": item.title,
                "status": status,
            })
        })
        .collect();

    let last = sess.memory.last_lead_turn.as_ref();
    json!({
        "ok": true,
        "session_id": sess.id,
        "title": sess.title,
        "working_dir": sess.working_dir,
        "branch": sess.branch,
        "total_turns": total_turns,
        "matched_turns": matched_turns,
        "returned_from": returned_from,
        "returned_count": returned_count,
        "memory": {
            "last_lead_backend": last.map(|l| l.backend),
            "last_lead_model": last.map(|l| l.model_display_name.clone()),
            "last_lead_conversation_id": last.and_then(|l| l.conversation_id.clone()),
            "providers": providers,
        },
        "checklist": checklist,
        "turns": turns,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        ChecklistItem, EffortLevel, ModelSpec, SandboxMode, TokenUsage, delegated_worker_id,
    };
    use chrono::Local;

    fn cfg_native_agy() -> MuConfig {
        let mut c = MuConfig::default();
        c.providers.engine = HarnessEngine::NativeClis;
        c.providers.gemini_bin = "agy".into();
        c.providers.claude_bin = "claude".into();
        c.providers.claude_use_native_cli = true;
        c
    }

    fn cfg_pi_engine() -> MuConfig {
        let mut c = MuConfig::default();
        c.providers.engine = HarnessEngine::PiTokenEfficient;
        c.providers.claude_use_native_cli = false;
        c.providers.gemini_bin = "agy".into();
        c
    }

    fn make_lead(model: ModelSpec) -> AgentNode {
        let mut n = AgentNode::new_subagent();
        n.id = "lead".into();
        n.role = "Project Lead".into();
        n.kind = AgentRoleKind::Lead;
        n.model = model;
        n.sandbox = SandboxMode::MainWorkspace;
        n
    }

    fn make_prompt(id: &str, text: &str) -> FlightEntry {
        FlightEntry::Prompt {
            id: id.into(),
            text: text.into(),
            timestamp: Local::now(),
            checkpoint: None,
            badge: None,
        }
    }

    fn make_queued_prompt(id: &str, text: &str) -> FlightEntry {
        FlightEntry::Prompt {
            id: id.into(),
            text: text.into(),
            timestamp: Local::now(),
            checkpoint: None,
            badge: Some("Queued".into()),
        }
    }

    fn make_turn(
        id: &str,
        role: &str,
        kind: AgentRoleKind,
        model: ModelSpec,
        body: &str,
        tools: Vec<ToolCallEntry>,
    ) -> FlightEntry {
        FlightEntry::AgentTurn {
            id: id.into(),
            role: role.into(),
            kind,
            model,
            effort: EffortLevel::Medium,
            ultracode: false,
            worker_badge: None,
            body: body.into(),
            duration_label: "1s".into(),
            tokens: TokenUsage::default(),
            tokens_per_sec: None,
            tools,
            streaming: false,
            thinking: false,
            thinking_ms: 0,
            thinking_started_at: None,
            thought_text: String::new(),
            details_expanded: false,
            parsed_segments: Vec::new(),
            parsed_body_len: 0,
        }
    }

    fn make_tool(verb: &str, target: &str, added: usize, removed: usize) -> ToolCallEntry {
        ToolCallEntry {
            id: "t1".into(),
            verb: verb.into(),
            target: target.into(),
            added,
            removed,
            lines: vec!["+line1".into(), "-line0".into()],
            expanded: false,
        }
    }

    fn gemini_neon() -> ModelSpec {
        ModelSpec {
            display_name: "Gemini 4 Neon".into(),
            cli_model_id: "gemini-4-neon".into(),
            pi_model_id: "gemini-4-neon".into(),
            provider: Provider::Google,
        }
    }

    fn gemini_carbon() -> ModelSpec {
        ModelSpec {
            display_name: "Gemini 4 Carbon".into(),
            cli_model_id: "gemini-4-carbon".into(),
            pi_model_id: "gemini-4-carbon".into(),
            provider: Provider::Google,
        }
    }

    fn gpt_model() -> ModelSpec {
        ModelSpec {
            display_name: "GPT-5.2".into(),
            cli_model_id: "gpt-5.2".into(),
            pi_model_id: "gpt-5.2".into(),
            provider: Provider::OpenAI,
        }
    }

    fn make_session(entries: Vec<FlightEntry>, memory: SessionMemory) -> Session {
        let mut sess = Session::new_blank(
            r"C:\My Code\mu".into(),
            "main".into(),
            vec![make_lead(ModelSpec::opus_5_5())],
            1,
        );
        sess.id = "sess-test".into();
        sess.title = "Handoff Test".into();
        sess.entries = entries;
        sess.memory = memory;
        sess
    }

    #[test]
    fn fresh_session_turn_one_returns_none() {
        let cfg = cfg_native_agy();
        let sess = make_session(vec![make_prompt("p1", "hello")], SessionMemory::default());
        assert!(plan_lead_switch_handoff(&sess, &make_lead(ModelSpec::opus_5_5()), &cfg, Some("p1")).is_none());
    }

    #[test]
    fn same_backend_and_same_backend_model_switch_return_none() {
        let cfg = cfg_native_agy();
        let mut mem = SessionMemory::default();
        mem.claude_session_id = Some("c1".into());
        mem.record_lead_turn(
            LeadBackend::Claude,
            Provider::Anthropic,
            ModelSpec::opus_5_5().display_name,
            ModelSpec::opus_5_5().cli_model_id,
            None,
            2,
        );
        let entries = vec![
            make_prompt("p1", "hi"),
            make_turn("lead", "Project Lead", AgentRoleKind::Lead, ModelSpec::opus_5_5(), "hello", vec![]),
            make_prompt("p2", "next"),
        ];
        let sess = make_session(entries, mem);
        assert!(plan_lead_switch_handoff(&sess, &make_lead(ModelSpec::opus_5_5()), &cfg, Some("p2")).is_none());
        assert!(plan_lead_switch_handoff(&sess, &make_lead(ModelSpec::sonnet()), &cfg, Some("p2")).is_none());

        // Agy Neon -> Agy Carbon
        let mut mem_agy = SessionMemory::default();
        mem_agy.agy_conversation_id = Some("a1".into());
        mem_agy.record_lead_turn(
            LeadBackend::Agy,
            Provider::Google,
            "Gemini 4 Neon".into(),
            "gemini-4-neon".into(),
            None,
            2,
        );
        let sess_agy = make_session(
            vec![
                make_prompt("p1", "hi"),
                make_turn("lead", "Project Lead", AgentRoleKind::Lead, gemini_neon(), "ok", vec![]),
                make_prompt("p2", "next"),
            ],
            mem_agy,
        );
        assert!(plan_lead_switch_handoff(&sess_agy, &make_lead(gemini_carbon()), &cfg, Some("p2")).is_none());

        // Pi OpenAI -> Pi Google (ultra route via Pi)
        let mut pi_cfg = cfg_pi_engine();
        pi_cfg.providers.gemini_route = crate::config::GeminiRoute::PiGoogleAiUltra;
        let mut mem_pi = SessionMemory::default();
        mem_pi.pi_session_id = Some("pi-1".into());
        mem_pi.record_lead_turn(
            LeadBackend::Pi,
            Provider::OpenAI,
            "GPT-5.2".into(),
            "gpt-5.2".into(),
            None,
            2,
        );
        let sess_pi = make_session(
            vec![
                make_prompt("p1", "hi"),
                make_turn("lead", "Project Lead", AgentRoleKind::Lead, gpt_model(), "done", vec![]),
                make_prompt("p2", "next"),
            ],
            mem_pi,
        );
        assert!(plan_lead_switch_handoff(&sess_pi, &make_lead(gemini_neon()), &pi_cfg, Some("p2")).is_none());
    }

    #[test]
    fn cross_backend_switches_produce_full_handoff_with_provenance_and_hints() {
        let cfg = cfg_native_agy();
        let mut mem = SessionMemory::default();
        mem.claude_session_id = Some("claude-abc".into());
        mem.record_lead_turn(
            LeadBackend::Claude,
            Provider::Anthropic,
            "Claude Opus 5.5".into(),
            "opus".into(),
            None,
            2,
        );
        let mut sess = make_session(
            vec![
                make_prompt("p1", "fix auth bug"),
                make_turn(
                    "lead",
                    "Project Lead",
                    AgentRoleKind::Lead,
                    ModelSpec::opus_5_5(),
                    "Updated token refresh.\n```mu_delegate\n{\"tasks\":[]}\n```\nDone.",
                    vec![make_tool("Edit", "src/auth.rs", 12, 3)],
                ),
                make_prompt("p2", "continue with tests"),
            ],
            mem,
        );
        sess.checklist = vec![ChecklistItem {
            title: "Fix token refresh".into(),
            status: ChecklistStatus::Done,
        }];

        // Claude -> Agy
        let plan = plan_lead_switch_handoff(&sess, &make_lead(gemini_neon()), &cfg, Some("p2"))
            .expect("Claude -> Agy should handoff");
        assert_eq!(plan.mode, HandoffMode::Full);
        assert_eq!(plan.to_backend, LeadBackend::Agy);
        assert_eq!(plan.prior_providers.len(), 1);
        assert_eq!(plan.prior_providers[0].backend, LeadBackend::Claude);
        assert_eq!(plan.prior_providers[0].conversation_id.as_deref(), Some("claude-abc"));
        assert!(plan.transcript_block.contains("[Tools: Edit src/auth.rs (+12/-3)]"));
        assert!(plan.transcript_block.contains("[delegated to workers]"));
        assert!(plan.checklist_block.contains("- [done] Fix token refresh"));
        let rendered = render_switch_handoff_prompt(&plan, Some(Path::new(r"C:\mu\mu-ctl.mjs")));
        assert!(rendered.contains("<mu_model_switch_context mode=\"full\">"));
        assert!(rendered.contains("do NOT scan provider log directories"));
        assert!(rendered.contains("transcript # allow-shell"));
        assert!(rendered.contains("claude-abc"));

        // Claude -> Codex
        let plan_codex = plan_lead_switch_handoff(&sess, &make_lead(gpt_model()), &cfg, Some("p2"))
            .expect("Claude -> Codex should handoff");
        assert_eq!(plan_codex.mode, HandoffMode::Full);
        assert_eq!(plan_codex.to_backend, LeadBackend::Codex);

        // Agy -> Pi
        let pi_cfg = cfg_pi_engine();
        let mut mem_agy = SessionMemory::default();
        mem_agy.agy_conversation_id = Some("agy-1".into());
        mem_agy.record_lead_turn(
            LeadBackend::Agy,
            Provider::Google,
            "Gemini 4 Neon".into(),
            "gemini-4-neon".into(),
            None,
            2,
        );
        let sess_agy = make_session(
            vec![
                make_prompt("p1", "hi"),
                make_turn("lead", "Project Lead", AgentRoleKind::Lead, gemini_neon(), "ok", vec![]),
                make_prompt("p2", "next"),
            ],
            mem_agy,
        );
        let plan_pi = plan_lead_switch_handoff(&sess_agy, &make_lead(gpt_model()), &pi_cfg, Some("p2"))
            .expect("Agy -> Pi should handoff");
        assert_eq!(plan_pi.mode, HandoffMode::Full);
        assert_eq!(plan_pi.to_backend, LeadBackend::Pi);

        // Pi -> Claude
        let mut mem_pi = SessionMemory::default();
        mem_pi.pi_session_id = Some("pi-1".into());
        mem_pi.record_lead_turn(
            LeadBackend::Pi,
            Provider::OpenAI,
            "GPT-5.2".into(),
            "gpt-5.2".into(),
            None,
            2,
        );
        let sess_pi = make_session(
            vec![
                make_prompt("p1", "hi"),
                make_turn("lead", "Project Lead", AgentRoleKind::Lead, gpt_model(), "done", vec![]),
                make_prompt("p2", "next"),
            ],
            mem_pi,
        );
        let plan_claude =
            plan_lead_switch_handoff(&sess_pi, &make_lead(ModelSpec::opus_5_5()), &cfg, Some("p2"))
                .expect("Pi -> Claude should handoff");
        assert_eq!(plan_claude.mode, HandoffMode::Full);
        assert_eq!(plan_claude.to_backend, LeadBackend::Claude);
    }

    #[test]
    fn round_trip_switch_produces_delta_with_only_missed_turns() {
        let cfg = cfg_native_agy();
        let mut mem = SessionMemory::default();
        mem.claude_session_id = Some("c1".into());
        mem.agy_conversation_id = Some("a1".into());
        mem.record_lead_turn(
            LeadBackend::Claude,
            Provider::Anthropic,
            "Claude Opus 5.5".into(),
            "opus".into(),
            None,
            2,
        );
        mem.record_lead_turn(
            LeadBackend::Agy,
            Provider::Google,
            "Gemini 4 Neon".into(),
            "gemini-4-neon".into(),
            None,
            4,
        );
        let entries = vec![
            make_prompt("p1", "claude prompt"),
            make_turn("l1", "Project Lead", AgentRoleKind::Lead, ModelSpec::opus_5_5(), "claude answer", vec![]),
            make_prompt("p2", "agy prompt"),
            make_turn("l2", "Project Lead", AgentRoleKind::Lead, gemini_neon(), "agy answer", vec![]),
            make_prompt("p3", "back to claude"),
        ];
        let sess = make_session(entries, mem);
        let plan = plan_lead_switch_handoff(&sess, &make_lead(ModelSpec::opus_5_5()), &cfg, Some("p3"))
            .expect("round-trip should produce delta");
        assert_eq!(plan.mode, HandoffMode::Delta);
        assert!(plan.transcript_block.contains("agy prompt"));
        assert!(plan.transcript_block.contains("agy answer"));
        assert!(!plan.transcript_block.contains("claude prompt"));
        assert!(!plan.transcript_block.contains("claude answer"));
        assert!(plan.notice_text.starts_with("Caught up Claude Opus 5.5"));
    }

    #[test]
    fn three_way_switch_lists_both_prior_providers_most_recent_first() {
        let cfg = cfg_native_agy();
        let mut mem = SessionMemory::default();
        mem.claude_session_id = Some("c1".into());
        mem.agy_conversation_id = Some("a1".into());
        mem.record_lead_turn(
            LeadBackend::Claude,
            Provider::Anthropic,
            "Claude Opus 5.5".into(),
            "opus".into(),
            None,
            2,
        );
        mem.record_lead_turn(
            LeadBackend::Agy,
            Provider::Google,
            "Gemini 4 Neon".into(),
            "gemini-4-neon".into(),
            None,
            4,
        );
        let entries = vec![
            make_prompt("p1", "claude task"),
            make_turn("l1", "Project Lead", AgentRoleKind::Lead, ModelSpec::opus_5_5(), "claude reply", vec![]),
            make_prompt("p2", "agy task"),
            make_turn("l2", "Project Lead", AgentRoleKind::Lead, gemini_neon(), "agy reply", vec![]),
            make_prompt("p3", "codex task"),
        ];
        let sess = make_session(entries, mem);
        let plan = plan_lead_switch_handoff(&sess, &make_lead(gpt_model()), &cfg, Some("p3"))
            .expect("three-way should produce full handoff");
        assert_eq!(plan.mode, HandoffMode::Full);
        assert_eq!(plan.prior_providers.len(), 2);
        assert_eq!(plan.prior_providers[0].backend, LeadBackend::Agy);
        assert_eq!(plan.prior_providers[1].backend, LeadBackend::Claude);
    }

    #[test]
    fn legacy_session_without_watermarks_handles_stay_switch_and_return() {
        let cfg = cfg_native_agy();
        let mut mem = SessionMemory::default();
        mem.claude_session_id = Some("legacy-c".into());

        let base_entries = vec![
            make_prompt("p1", "old claude prompt"),
            make_turn("l1", "Project Lead", AgentRoleKind::Lead, ModelSpec::opus_5_5(), "old claude reply", vec![]),
            make_prompt("p2", "follow up"),
        ];
        let sess = make_session(base_entries.clone(), mem.clone());
        // Staying on Claude -> None
        assert!(plan_lead_switch_handoff(&sess, &make_lead(ModelSpec::opus_5_5()), &cfg, Some("p2")).is_none());

        // Switching to Agy -> Full with Claude provenance
        let full = plan_lead_switch_handoff(&sess, &make_lead(gemini_neon()), &cfg, Some("p2"))
            .expect("legacy Claude -> Agy should be Full");
        assert_eq!(full.mode, HandoffMode::Full);
        assert_eq!(full.prior_providers[0].backend, LeadBackend::Claude);
        assert_eq!(full.prior_providers[0].conversation_id.as_deref(), Some("legacy-c"));

        // Returning to Claude after Agy turn (still no watermarks) -> Delta
        let mut mem2 = mem;
        mem2.agy_conversation_id = Some("legacy-a".into());
        let mut entries2 = base_entries;
        entries2.push(make_turn("l2", "Project Lead", AgentRoleKind::Lead, gemini_neon(), "agy handled this", vec![]));
        entries2.push(make_prompt("p3", "back to claude"));
        let sess2 = make_session(entries2, mem2);
        let delta = plan_lead_switch_handoff(&sess2, &make_lead(ModelSpec::opus_5_5()), &cfg, Some("p3"))
            .expect("legacy return to Claude should be Delta");
        assert_eq!(delta.mode, HandoffMode::Delta);
        assert!(delta.transcript_block.contains("agy handled this"));
        assert!(!delta.transcript_block.contains("old claude reply"));
    }

    #[test]
    fn reviewer_and_delegated_worker_turns_do_not_trigger_false_handoff() {
        let cfg = cfg_native_agy();
        let mut mem = SessionMemory::default();
        mem.claude_session_id = Some("c1".into());
        mem.record_lead_turn(
            LeadBackend::Claude,
            Provider::Anthropic,
            "Claude Opus 5.5".into(),
            "opus".into(),
            None,
            2,
        );
        let entries = vec![
            make_prompt("p1", "edit"),
            make_turn("l1", "Project Lead", AgentRoleKind::Lead, ModelSpec::opus_5_5(), "edited", vec![]),
            make_turn(
                &delegated_worker_id("l1", 0, 0),
                "Worker",
                AgentRoleKind::Worker,
                gemini_neon(),
                "worker output",
                vec![],
            ),
            make_turn("rev1", "Diff Reviewer", AgentRoleKind::Reviewer, gemini_neon(), "looks good", vec![]),
            make_queued_prompt("p2", "queued follow-up"),
            make_queued_prompt("p3", "another queued"),
        ];
        let sess = make_session(entries, mem);
        assert!(plan_lead_switch_handoff(&sess, &make_lead(ModelSpec::opus_5_5()), &cfg, None).is_none());
    }

    /// A run stopped while still thinking leaves only the user's message behind, and the CLI may
    /// have been killed before it saved it.
    #[test]
    fn stopped_message_is_resent_on_the_next_prompt() {
        let cfg = cfg_native_agy();
        let stopped = || FlightEntry::SystemNote { text: "Run stopped by user.".into(), is_error: false };
        let backends: [(LeadBackend, ModelSpec, fn(&mut SessionMemory)); 3] = [
            (LeadBackend::Claude, ModelSpec::opus_5_5(), |m| m.claude_session_id = Some("c1".into())),
            (LeadBackend::Codex, gpt_model(), |m| m.codex_thread_id = Some("t1".into())),
            (LeadBackend::Agy, gemini_neon(), |m| m.agy_conversation_id = Some("a1".into())),
        ];
        for (backend, model, bind) in backends {
            let lead = make_lead(model.clone());
            assert_eq!(resolve_lead_backend(&lead, &cfg), backend);
            let mut mem = SessionMemory::default();
            bind(&mut mem);
            mem.record_lead_turn(backend, model.provider, model.display_name.clone(), model.cli_model_id.clone(), None, 2);
            let entries = vec![
                make_prompt("p1", "hi"),
                make_turn("lead", "Project Lead", AgentRoleKind::Lead, model, "hello", vec![]),
                make_prompt("p2", "make S1 heavier"),
                make_queued_prompt("q1", "still waiting"),
                stopped(),
                make_prompt("p3", "Continue"),
            ];
            let plan = plan_lead_switch_handoff(&make_session(entries, mem), &lead, &cfg, Some("p3"))
                .expect("the stopped message is attached");
            assert_eq!((plan.mode, plan.missed_turn_count), (HandoffMode::Delta, 1));
            assert!(plan.transcript_block.contains("make S1 heavier"));
            assert!(!plan.transcript_block.contains("still waiting"));
            assert!(plan.notice_text.starts_with("Resent 1 earlier turn"), "{}", plan.notice_text);
            assert!(!render_switch_handoff_prompt(&plan, None).contains("Switched Project Lead"));
        }

        // The very first message, stopped before the CLI even reported a conversation id.
        let first = vec![make_prompt("p1", "build a clock"), stopped(), make_prompt("p2", "Continue")];
        let plan = plan_lead_switch_handoff(
            &make_session(first, SessionMemory::default()), &make_lead(ModelSpec::opus_5_5()), &cfg, Some("p2"),
        ).expect("attached");
        assert!(plan.transcript_block.contains("build a clock"));
    }

    #[test]
    fn clear_compact_fork_and_empty_retry_edge_cases() {
        let cfg = cfg_native_agy();

        // /clear suppresses pre-clear handoff
        let mut mem_clear = SessionMemory::default();
        mem_clear.context_floor = 3;
        let sess_clear = make_session(
            vec![
                make_prompt("p1", "old"),
                make_turn("l1", "Project Lead", AgentRoleKind::Lead, ModelSpec::opus_5_5(), "old reply", vec![]),
                FlightEntry::SystemNote { text: "Conversation memory reset.".into(), is_error: false },
                make_prompt("p2", "fresh"),
            ],
            mem_clear,
        );
        assert!(plan_lead_switch_handoff(&sess_clear, &make_lead(gemini_neon()), &cfg, Some("p2")).is_none());

        // /compact preserves compaction summary + post-compaction turns
        let mut mem_compact = SessionMemory::default();
        mem_compact.context_floor = 2;
        mem_compact.claude_session_id = Some("c-after".into());
        mem_compact.record_lead_turn(
            LeadBackend::Claude,
            Provider::Anthropic,
            "Claude Opus 5.5".into(),
            "opus".into(),
            None,
            5,
        );
        let sess_compact = make_session(
            vec![
                make_prompt("p0", "ancient"),
                make_turn("l0", "Project Lead", AgentRoleKind::Lead, ModelSpec::opus_5_5(), "ancient reply", vec![]),
                FlightEntry::SystemNote { text: "Context compacted (Balanced · kept 2 milestones).\n- User: ancient".into(), is_error: false },
                make_prompt("p1", "after compact"),
                make_turn("l1", "Project Lead", AgentRoleKind::Lead, ModelSpec::opus_5_5(), "post compact answer", vec![]),
                make_prompt("p2", "switch to agy"),
            ],
            mem_compact,
        );
        let plan_compact = plan_lead_switch_handoff(&sess_compact, &make_lead(gemini_neon()), &cfg, Some("p2"))
            .expect("switch after compact should include summary + post-compact");
        assert!(plan_compact.transcript_block.contains("Compacted Summary"));
        assert!(plan_compact.transcript_block.contains("post compact answer"));
        assert!(!plan_compact.transcript_block.contains("ancient reply"));

        // Fork (cleared memory with prior entries) -> Full handoff
        let sess_fork = make_session(
            vec![
                make_prompt("p1", "before fork"),
                make_turn("l1", "Project Lead", AgentRoleKind::Lead, ModelSpec::opus_5_5(), "fork context", vec![]),
                make_prompt("p2", "after fork"),
            ],
            SessionMemory::default(),
        );
        let plan_fork = plan_lead_switch_handoff(&sess_fork, &make_lead(ModelSpec::opus_5_5()), &cfg, Some("p2"))
            .expect("fork should trigger Full handoff");
        assert_eq!(plan_fork.mode, HandoffMode::Full);

        // Turn-1 error retry (empty AgentTurn): "retry" alone would say nothing to retry.
        let sess_retry = make_session(
            vec![
                make_prompt("p1", "first try"),
                make_turn("l1", "Project Lead", AgentRoleKind::Lead, ModelSpec::opus_5_5(), "", vec![]),
                FlightEntry::SystemNote { text: "Network timeout".into(), is_error: true },
                make_prompt("p2", "retry"),
            ],
            SessionMemory::default(),
        );
        let plan_retry = plan_lead_switch_handoff(&sess_retry, &make_lead(gemini_neon()), &cfg, Some("p2"))
            .expect("the failed message is attached");
        assert!(plan_retry.transcript_block.contains("first try"));
    }

    #[test]
    fn long_history_respects_budget_and_matches_transcript_indices() {
        let cfg = cfg_native_agy();
        let mut entries = Vec::new();
        for i in 0..40 {
            entries.push(make_prompt(&format!("p{i}"), &format!("user message {i} {}", "u".repeat(300))));
            entries.push(make_turn(
                &format!("l{i}"),
                "Project Lead",
                AgentRoleKind::Lead,
                ModelSpec::opus_5_5(),
                &format!("assistant reply {i}\n\n{}", "a".repeat(2500)),
                vec![make_tool("Read", &format!("src/file_{i}.rs"), 0, 0)],
            ));
        }
        entries.push(make_prompt("p-last", "switch now"));

        let sess = make_session(entries, SessionMemory::default());
        let plan = plan_lead_switch_handoff(&sess, &make_lead(gemini_neon()), &cfg, Some("p-last"))
            .expect("long history should produce plan");
        assert!(plan.transcript_block.chars().count() <= HANDOFF_TRANSCRIPT_CHAR_BUDGET + 200);
        assert!(plan.omitted_earlier_turns > 0);
        assert_eq!(plan.total_turn_count, 80);
        assert!(plan.transcript_block.contains("### Turn #79 · Project Lead"));
        assert!(plan.transcript_block.contains("[Tools: Read src/file_39.rs]"));

        let resp = build_transcript_response(&sess, &json!({"from": 79, "limit": 1}));
        assert_eq!(resp["turns"][0]["index"], 79);
        assert!(resp["turns"][0]["text"].as_str().unwrap().contains("assistant reply 39"));
    }

    #[test]
    fn resolve_provider_log_path_in_home_covers_all_backends_and_rejects_traversal() {
        let tmp = std::env::temp_dir().join(format!("mu-handoff-test-{}", uuid::Uuid::new_v4()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        // Agy transcript.jsonl + brain dir fallback
        let agy_tx = tmp
            .join(".gemini/antigravity-cli/brain/agy-123/.system_generated/logs/transcript.jsonl");
        std::fs::create_dir_all(agy_tx.parent().unwrap()).unwrap();
        std::fs::write(&agy_tx, "{}\n").unwrap();
        assert_eq!(
            resolve_provider_log_path_in_home(&tmp, LeadBackend::Agy, "agy-123", Path::new("")),
            Some(agy_tx)
        );
        let agy_dir = tmp.join(".gemini/antigravity-cli/brain/agy-dir-only");
        std::fs::create_dir_all(&agy_dir).unwrap();
        assert_eq!(
            resolve_provider_log_path_in_home(&tmp, LeadBackend::Agy, "agy-dir-only", Path::new("")),
            Some(agy_dir)
        );

        // Claude direct encoded cwd + fallback project scan
        assert_eq!(encode_claude_project_dir(Path::new(r"C:\My Code\mu")), "C--My-Code-mu");
        let claude_direct = tmp.join(".claude/projects/C--My-Code-mu/c-111.jsonl");
        std::fs::create_dir_all(claude_direct.parent().unwrap()).unwrap();
        std::fs::write(&claude_direct, "{}\n").unwrap();
        assert_eq!(
            resolve_provider_log_path_in_home(
                &tmp,
                LeadBackend::Claude,
                "c-111",
                Path::new(r"C:\My Code\mu")
            ),
            Some(claude_direct)
        );
        let claude_fallback = tmp.join(".claude/projects/other-proj/c-222.jsonl");
        std::fs::create_dir_all(claude_fallback.parent().unwrap()).unwrap();
        std::fs::write(&claude_fallback, "{}\n").unwrap();
        assert_eq!(
            resolve_provider_log_path_in_home(
                &tmp,
                LeadBackend::Claude,
                "c-222",
                Path::new(r"C:\My Code\mu")
            ),
            Some(claude_fallback)
        );

        // Codex newest YYYY/MM/DD rollout .jsonl and .jsonl.zst
        let codex_old = tmp.join(".codex/sessions/2026/01/02/rollout-thread-xyz.jsonl");
        let codex_new = tmp.join(".codex/sessions/2026/12/20/rollout-thread-xyz.jsonl.zst");
        std::fs::create_dir_all(codex_old.parent().unwrap()).unwrap();
        std::fs::create_dir_all(codex_new.parent().unwrap()).unwrap();
        std::fs::write(&codex_old, "{}\n").unwrap();
        std::fs::write(&codex_new, "zst").unwrap();
        assert_eq!(
            resolve_provider_log_path_in_home(&tmp, LeadBackend::Codex, "thread-xyz", Path::new("")),
            Some(codex_new)
        );

        // Pi and GeminiCli always return None
        assert_eq!(
            resolve_provider_log_path_in_home(&tmp, LeadBackend::Pi, "pi-1", Path::new("")),
            None
        );
        assert_eq!(
            resolve_provider_log_path_in_home(&tmp, LeadBackend::GeminiCli, "g-1", Path::new("")),
            None
        );

        // Path traversal rejection
        for bad in ["", "../evil", "..\\evil", "a/b", "a\\b", "id\0evil"] {
            assert_eq!(
                resolve_provider_log_path_in_home(&tmp, LeadBackend::Agy, bad, Path::new("")),
                None,
                "should reject {bad:?}"
            );
        }

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn build_transcript_response_pagination_query_truncation_tools_and_memory() {
        let mut mem = SessionMemory::default();
        mem.pi_session_id = Some("pi-99".into());
        mem.record_lead_turn(
            LeadBackend::Pi,
            Provider::OpenAI,
            "GPT-5.2".into(),
            "gpt-5.2".into(),
            None,
            4,
        );
        let entries = vec![
            make_prompt("p1", "alpha first prompt"),
            make_turn(
                "l1",
                "Project Lead",
                AgentRoleKind::Lead,
                gpt_model(),
                &"x".repeat(500),
                vec![make_tool("Edit", "src/special_target.rs", 5, 1)],
            ),
            make_prompt("p2", "beta second prompt"),
            make_turn("l2", "Project Lead", AgentRoleKind::Lead, gpt_model(), "omega final", vec![]),
        ];
        let sess = make_session(entries, mem);

        // Default tail anchoring with limit
        let tail = build_transcript_response(&sess, &json!({"limit": 2}));
        assert_eq!(tail["ok"], true);
        assert_eq!(tail["total_turns"], 4);
        assert_eq!(tail["returned_from"], 2);
        assert_eq!(tail["returned_count"], 2);
        assert_eq!(tail["turns"][0]["index"], 2);
        assert_eq!(tail["turns"][1]["index"], 3);

        // Memory provenance payload (Pi log_path is null)
        assert_eq!(tail["memory"]["last_lead_backend"], "pi");
        assert_eq!(tail["memory"]["last_lead_model"], "GPT-5.2");
        assert_eq!(tail["memory"]["last_lead_conversation_id"], "pi-99");
        assert_eq!(tail["memory"]["providers"][0]["session_id"], "pi-99");
        assert!(tail["memory"]["providers"][0]["log_path"].is_null());

        // Query filtering matches tool targets and defaults from=0
        let q = build_transcript_response(&sess, &json!({"query": "special_target"}));
        assert_eq!(q["matched_turns"], 1);
        assert_eq!(q["returned_from"], 1);
        assert_eq!(q["turns"][0]["index"], 1);

        // max_chars truncation (clamped min 200) and tool previews
        let t_with_prev = build_transcript_response(
            &sess,
            &json!({"from": 1, "limit": 1, "max_chars": 200, "include_tools": true, "include_tool_previews": true}),
        );
        assert_eq!(t_with_prev["turns"][0]["truncated"], true);
        assert_eq!(t_with_prev["turns"][0]["text"].as_str().unwrap().chars().count(), 200);
        assert!(t_with_prev["turns"][0]["tools"][0].get("preview").is_some());

        // include_tools = false omits tools key
        let t_no_tools = build_transcript_response(
            &sess,
            &json!({"from": 1, "limit": 1, "include_tools": false}),
        );
        assert!(t_no_tools["turns"][0].get("tools").is_none());
    }

    #[test]
    fn budget_truncation_is_strictly_contiguous_at_boundary() {
        let cfg = cfg_native_agy();
        // Build 6 recent detailed turns (~2,775 chars each, leaving ~5,150 chars for compact turns).
        let recent_entries: Vec<FlightEntry> = (0..6)
            .map(|i| {
                if i % 2 == 0 {
                    make_prompt(&format!("rp{i}"), &"r".repeat(2775))
                } else {
                    make_turn(
                        &format!("rl{i}"),
                        "Project Lead",
                        AgentRoleKind::Lead,
                        ModelSpec::opus_5_5(),
                        &"r".repeat(2775),
                        vec![],
                    )
                }
            })
            .collect();

        // Compute exact remaining budget after the 6 detailed turns.
        let mut recent_used = 0usize;
        for (idx, e) in recent_entries.iter().enumerate() {
            let sep = if idx == 0 { 0 } else { 2 };
            recent_used += sep + format_detailed_turn(idx, e).chars().count();
        }
        let mut remaining = HANDOFF_TRANSCRIPT_CHAR_BUDGET.saturating_sub(recent_used);

        // Add older long turns (~350-char snippet) until remaining sits between
        // COMPACT_BUDGET_FLOOR and one full long compact line's `need`.
        let mut filler_long = 0usize;
        loop {
            let probe = make_prompt("probe", &"x".repeat(350));
            let need = 2 + format_compact_turn(filler_long + 2, &probe).chars().count();
            if remaining <= need {
                assert!(
                    remaining > COMPACT_BUDGET_FLOOR,
                    "expected remaining ({remaining}) > COMPACT_BUDGET_FLOOR ({COMPACT_BUDGET_FLOOR})"
                );
                break;
            }
            remaining -= need;
            filler_long += 1;
        }

        // Turn #0 is tiny (~5 chars); turn #1 is long (~350 chars) right at the budget boundary.
        let tiny_entry = make_prompt("p-tiny", "hello");
        let tiny_need = 2 + format_compact_turn(0, &tiny_entry).chars().count();
        assert!(
            tiny_need <= remaining,
            "tiny turn ({tiny_need}) must fit in remaining ({remaining}) so continue would create a gap"
        );

        let mut entries = Vec::new();
        entries.push(tiny_entry);
        entries.push(make_prompt("p-boundary-long", &"L".repeat(350)));
        for i in 0..filler_long {
            entries.push(make_prompt(&format!("p-fill-{i}"), &"x".repeat(350)));
        }
        entries.extend(recent_entries);
        entries.push(make_prompt("p-last", "switch"));

        let sess = make_session(entries, SessionMemory::default());
        let plan = plan_lead_switch_handoff(&sess, &make_lead(gemini_neon()), &cfg, Some("p-last"))
            .expect("should produce handoff plan");

        let included_indices: Vec<usize> = plan
            .transcript_block
            .lines()
            .filter_map(|line| {
                let rest = line.strip_prefix("### Turn #")?;
                let num = rest.split_whitespace().next()?;
                num.parse::<usize>().ok()
            })
            .collect();
        assert!(!included_indices.is_empty());
        for pair in included_indices.windows(2) {
            assert_eq!(
                pair[1],
                pair[0] + 1,
                "included turn indices must be strictly contiguous: {included_indices:?}"
            );
        }
        assert_eq!(plan.omitted_earlier_turns, 2);
        assert_eq!(plan.first_included_turn_index, Some(2));
        let omitted_from = plan
            .first_included_turn_index
            .unwrap()
            .saturating_sub(plan.omitted_earlier_turns);
        assert_eq!(omitted_from + plan.omitted_earlier_turns, plan.first_included_turn_index.unwrap());
        assert!(!plan.transcript_block.contains("### Turn #0 ·"));
        assert!(!plan.transcript_block.contains("### Turn #1 ·"));
        assert!(plan.transcript_block.contains("### Turn #2 ·"));
    }

    #[test]
    fn omitted_slice_hint_caps_limit_at_50() {
        let cfg = cfg_native_agy();
        let mut entries = Vec::new();
        for i in 0..100 {
            if i % 2 == 0 {
                entries.push(make_prompt(
                    &format!("p{i}"),
                    &format!("prompt {i} {}", "p".repeat(2500)),
                ));
            } else {
                entries.push(make_turn(
                    &format!("l{i}"),
                    "Project Lead",
                    AgentRoleKind::Lead,
                    ModelSpec::opus_5_5(),
                    &format!("reply {i} {}", "r".repeat(2500)),
                    vec![],
                ));
            }
        }
        entries.push(make_prompt("p-last", "switch"));

        let sess = make_session(entries, SessionMemory::default());
        let plan = plan_lead_switch_handoff(&sess, &make_lead(gemini_neon()), &cfg, Some("p-last"))
            .expect("long history should produce handoff plan");
        assert!(
            plan.omitted_earlier_turns > 50,
            "expected > 50 omitted turns, got {}",
            plan.omitted_earlier_turns
        );
        let omitted_from = plan
            .first_included_turn_index
            .unwrap()
            .saturating_sub(plan.omitted_earlier_turns);
        let rendered = render_switch_handoff_prompt(&plan, Some(Path::new(r"C:\mu\mu-ctl.mjs")));
        let expected = format!(
            "Omitted earlier slice: from={omitted_from}, limit=50 (first 50 of {} omitted turns).",
            plan.omitted_earlier_turns
        );
        assert!(
            rendered.contains(&expected),
            "expected rendered prompt to contain {expected:?}, got:\n{rendered}"
        );
    }

    #[test]
    fn forked_session_under_pi_engine_infers_pi_for_prior_openai_turn() {
        let mut pi_cfg = cfg_pi_engine();
        pi_cfg.providers.claude_bin = "claude".into();
        pi_cfg.providers.gemini_route = crate::config::GeminiRoute::PiGoogleAiUltra;

        // Direct checks on infer_legacy_backend with empty SessionMemory.
        let empty = SessionMemory::default();
        assert_eq!(infer_legacy_backend(Provider::OpenAI, &empty, &pi_cfg), LeadBackend::Pi);
        assert_eq!(infer_legacy_backend(Provider::Anthropic, &empty, &pi_cfg), LeadBackend::Pi);
        assert_eq!(infer_legacy_backend(Provider::Google, &empty, &pi_cfg), LeadBackend::Pi);

        let mut pi_cfg_native_claude = pi_cfg.clone();
        pi_cfg_native_claude.providers.claude_use_native_cli = true;
        assert_eq!(
            infer_legacy_backend(Provider::Anthropic, &empty, &pi_cfg_native_claude),
            LeadBackend::Claude
        );

        let mut pi_cfg_blank_claude_bin = pi_cfg_native_claude.clone();
        pi_cfg_blank_claude_bin.providers.claude_bin = "   ".into();
        assert_eq!(
            infer_legacy_backend(Provider::Anthropic, &empty, &pi_cfg_blank_claude_bin),
            LeadBackend::Pi
        );

        let native_cfg = cfg_native_agy();
        assert_eq!(
            infer_legacy_backend(Provider::OpenAI, &empty, &native_cfg),
            LeadBackend::Codex
        );

        // End-to-end forked session plan under PiTokenEfficient with prior OpenAI Lead turn.
        let sess = make_session(
            vec![
                make_prompt("p1", "initial task"),
                make_turn(
                    "l1",
                    "Project Lead",
                    AgentRoleKind::Lead,
                    gpt_model(),
                    "handled via Pi",
                    vec![],
                ),
                make_prompt("p2", "continue after fork"),
            ],
            SessionMemory::default(),
        );
        let plan = plan_lead_switch_handoff(&sess, &make_lead(ModelSpec::opus_5_5()), &pi_cfg, Some("p2"))
            .expect("forked session should trigger full handoff");
        assert_eq!(plan.mode, HandoffMode::Full);
        assert_eq!(plan.prior_providers.len(), 1);
        assert_eq!(plan.prior_providers[0].backend, LeadBackend::Pi);
    }
}
