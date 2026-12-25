use chrono::{DateTime, Local};
use serde::Serialize;

use crate::model::{
    AgentNode, AgentRoleKind, ApprovalRequest, ChecklistItem, EffortLevel, FlightEntry, ModelSpec,
    Provider, Session, SessionMemory, SessionStatus, TokenUsage, ToolCallEntry,
};

/// Stack buffer feeding `blake3::Hasher::update` in 8 KiB (`8 * blake3::CHUNK_LEN`) batches:
/// eliminates per-field call overhead for tiny integers/tags/short strings while aligning flushes
/// to BLAKE3's 8-way AVX2 SIMD chunk width.
const HASH_BUF_LEN: usize = 8 * blake3::CHUNK_LEN;

/// 256-bit BLAKE3 content fingerprint over all serialized fields of a slice of `FlightEntry`
/// items, with explicit type, option, and length delimiters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ChunkFingerprint(blake3::Hash);

struct ChunkHasher {
    hasher: blake3::Hasher,
    buf: [u8; HASH_BUF_LEN],
    buf_len: usize,
}

impl ChunkHasher {
    #[inline]
    fn new(entry_count: usize) -> Self {
        let mut h = Self {
            hasher: blake3::Hasher::new(),
            buf: [0u8; HASH_BUF_LEN],
            buf_len: 0,
        };
        h.write_u64(entry_count as u64);
        h
    }

    #[inline]
    fn write_bytes(&mut self, bytes: &[u8]) {
        let avail = HASH_BUF_LEN - self.buf_len;
        if bytes.len() < avail {
            self.buf[self.buf_len..self.buf_len + bytes.len()].copy_from_slice(bytes);
            self.buf_len += bytes.len();
            return;
        }
        self.write_bytes_slow(bytes);
    }

    #[cold]
    fn write_bytes_slow(&mut self, mut bytes: &[u8]) {
        while !bytes.is_empty() {
            if self.buf_len == 0 && bytes.len() >= HASH_BUF_LEN {
                let whole = (bytes.len() / HASH_BUF_LEN) * HASH_BUF_LEN;
                self.hasher.update(&bytes[..whole]);
                bytes = &bytes[whole..];
                if bytes.is_empty() {
                    return;
                }
            }
            let avail = HASH_BUF_LEN - self.buf_len;
            let take = bytes.len().min(avail);
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&bytes[..take]);
            self.buf_len += take;
            bytes = &bytes[take..];
            if self.buf_len == HASH_BUF_LEN {
                self.hasher.update(&self.buf);
                self.buf_len = 0;
            }
        }
    }

    #[inline(always)]
    fn write_u8(&mut self, v: u8) {
        self.write_bytes(&[v]);
    }

    #[inline(always)]
    fn write_u32(&mut self, v: u32) {
        self.write_bytes(&v.to_le_bytes());
    }

    #[inline(always)]
    fn write_u64(&mut self, v: u64) {
        self.write_bytes(&v.to_le_bytes());
    }

    #[inline(always)]
    fn write_bool(&mut self, b: bool) {
        self.write_u8(u8::from(b));
    }

    #[inline]
    fn write_str(&mut self, s: &str) {
        let bytes = s.as_bytes();
        self.write_u64(bytes.len() as u64);
        self.write_bytes(bytes);
    }

    #[inline]
    fn write_opt_str(&mut self, s: Option<&str>) {
        match s {
            None => self.write_u8(0),
            Some(v) => {
                self.write_u8(1);
                self.write_str(v);
            }
        }
    }

    #[inline]
    fn finish(mut self) -> ChunkFingerprint {
        if self.buf_len > 0 {
            self.hasher.update(&self.buf[..self.buf_len]);
        }
        ChunkFingerprint(self.hasher.finalize())
    }
}

fn provider_tag(p: Provider) -> u8 {
    match p {
        Provider::Anthropic => 1,
        Provider::OpenAI => 2,
        Provider::Google => 3,
        Provider::XAi => 4,
    }
}

fn role_kind_tag(k: AgentRoleKind) -> u8 {
    match k {
        AgentRoleKind::Lead => 1,
        AgentRoleKind::Worker => 2,
        AgentRoleKind::Reviewer => 3,
    }
}

fn effort_tag(e: EffortLevel) -> u8 {
    match e {
        EffortLevel::Low => 1,
        EffortLevel::Medium => 2,
        EffortLevel::High => 3,
        EffortLevel::XHigh => 4,
        EffortLevel::Max => 5,
    }
}

/// Exhaustively hashes every serialized field of `entry` (no `..` wildcards: adding a field to
/// `FlightEntry`, `ModelSpec`, `TokenUsage`, or `ToolCallEntry` forces a compile error here).
fn fingerprint_entry(h: &mut ChunkHasher, entry: &FlightEntry) {
    match entry {
        FlightEntry::Prompt {
            id,
            text,
            timestamp,
            checkpoint,
            badge,
        } => {
            h.write_u8(1);
            h.write_str(id);
            h.write_str(text);
            h.write_u64(timestamp.timestamp() as u64);
            h.write_u32(timestamp.timestamp_subsec_nanos());
            h.write_u32(timestamp.offset().local_minus_utc() as u32);
            h.write_opt_str(checkpoint.as_deref());
            h.write_opt_str(badge.as_deref());
        }
        FlightEntry::AgentTurn {
            id,
            role,
            kind,
            model,
            effort,
            ultracode,
            worker_badge,
            body,
            duration_label,
            tokens,
            tokens_per_sec,
            tools,
            streaming,
            thinking: _,
            thinking_ms,
            thinking_started_at: _,
            thought_text,
            details_expanded: _,
            parsed_segments: _,
            parsed_body_len: _,
        } => {
            h.write_u8(2);
            h.write_str(id);
            h.write_str(role);
            h.write_u8(role_kind_tag(*kind));
            let ModelSpec {
                display_name,
                cli_model_id,
                pi_model_id,
                provider,
            } = model;
            h.write_str(display_name);
            h.write_str(cli_model_id);
            h.write_str(pi_model_id);
            h.write_u8(provider_tag(*provider));
            h.write_u8(effort_tag(*effort));
            h.write_bool(*ultracode);
            h.write_opt_str(worker_badge.as_deref());
            h.write_str(body);
            h.write_str(duration_label);
            let TokenUsage {
                input_tokens,
                output_tokens,
                cache_read_tokens,
            } = tokens;
            h.write_u64(*input_tokens);
            h.write_u64(*output_tokens);
            h.write_u64(*cache_read_tokens);
            match tokens_per_sec {
                None => h.write_u8(0),
                Some(v) => {
                    h.write_u8(1);
                    h.write_u32(v.to_bits());
                }
            }
            h.write_u64(tools.len() as u64);
            for tool in tools {
                let ToolCallEntry {
                    id,
                    verb,
                    target,
                    added,
                    removed,
                    lines,
                    expanded,
                } = tool;
                h.write_str(id);
                h.write_str(verb);
                h.write_str(target);
                h.write_u64(*added as u64);
                h.write_u64(*removed as u64);
                h.write_u64(lines.len() as u64);
                for line in lines {
                    h.write_str(line);
                }
                h.write_bool(*expanded);
            }
            h.write_bool(*streaming);
            h.write_u64(*thinking_ms);
            h.write_str(thought_text);
        }
        FlightEntry::SystemNote { text, is_error } => {
            h.write_u8(3);
            h.write_str(text);
            h.write_bool(*is_error);
        }
    }
}

pub(super) fn fingerprint_entries(entries: &[FlightEntry]) -> ChunkFingerprint {
    let mut h = ChunkHasher::new(entries.len());
    for entry in entries {
        fingerprint_entry(&mut h, entry);
    }
    h.finish()
}

/// Every persisted field of a `Session` in exact `Session` field order, with `entries` left empty:
/// those are saved one by one.
#[derive(Serialize)]
pub(super) struct SessionMeta<'a> {
    id: &'a str,
    title: &'a str,
    working_dir: &'a str,
    branch: &'a str,
    status: &'a SessionStatus,
    nodes: &'a [AgentNode],
    entries: [(); 0],
    pending_approval: &'a Option<ApprovalRequest>,
    total_tokens: &'a TokenUsage,
    last_turn_context_tokens: u64,
    memory: &'a SessionMemory,
    updated_at: &'a DateTime<Local>,
    plan_mode: bool,
    research_mode: bool,
    chat: bool,
    pub(super) research: Option<&'a crate::model::ResearchState>,
    stopped_by_user: bool,
    pending_compact_handoff: &'a Option<String>,
    checklist: &'a [ChecklistItem],
    automation_job_id: &'a Option<String>,
    pinned: bool,
    archived: bool,
    title_locked: bool,
    interrupted: crate::model::Interrupted,
    unfinished_workers: &'a [crate::model::UnfinishedWorker],
    parent_id: &'a Option<String>,
    children_folded: bool,
    side_tasks: &'a [crate::model::SideTask],
}

impl<'a> SessionMeta<'a> {
    /// Exhaustive destructuring of `Session` guarantees adding a field fails to compile until handled.
    pub(super) fn new(s: &'a Session) -> Self {
        let Session {
            id,
            title,
            working_dir,
            branch,
            status,
            nodes,
            entries: _,
            pending_approval,
            diffs: _,
            total_tokens,
            last_turn_context_tokens,
            memory,
            updated_at,
            plan_mode,
            research_mode,
            chat,
            research,
            stopped_by_user,
            pending_compact_handoff,
            terminal_lines: _,
            checklist,
            active_workers: _,
            automation_job_id,
            pinned,
            archived,
            title_locked,
            interrupted,
            unfinished_workers,
            parent_id,
            children_folded,
            side_tasks,
        } = s;
        Self {
            id,
            title,
            working_dir,
            branch,
            status,
            nodes,
            entries: [],
            pending_approval,
            total_tokens,
            last_turn_context_tokens: *last_turn_context_tokens,
            memory,
            updated_at,
            plan_mode: *plan_mode,
            research_mode: *research_mode,
            chat: *chat,
            research: research.as_ref(),
            stopped_by_user: *stopped_by_user,
            pending_compact_handoff,
            checklist,
            automation_job_id,
            pinned: *pinned,
            archived: *archived,
            title_locked: *title_locked,
            interrupted: *interrupted,
            unfinished_workers,
            parent_id,
            children_folded: *children_folded,
            side_tasks,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffered_chunk_hasher_matches_unbuffered_blake3_across_boundaries() {
        let sizes = [
            0usize,
            1,
            7,
            64,
            HASH_BUF_LEN - 9,
            HASH_BUF_LEN - 8,
            HASH_BUF_LEN - 1,
            HASH_BUF_LEN,
            HASH_BUF_LEN + 1,
            2 * HASH_BUF_LEN,
            2 * HASH_BUF_LEN + 13,
        ];
        for &size in &sizes {
            let payload: Vec<u8> = (0..size)
                .map(|i| (i.wrapping_mul(31) ^ (i >> 5)) as u8)
                .collect();

            let mut h = ChunkHasher::new(size);
            h.write_bytes(&payload);
            let got = h.finish().0;

            let mut expected = blake3::Hasher::new();
            expected.update(&(size as u64).to_le_bytes());
            expected.update(&payload);
            assert_eq!(got, expected.finalize(), "single write mismatch at size={size}");

            let mut h2 = ChunkHasher::new(3);
            h2.write_u8(0xAA);
            h2.write_bytes(&payload);
            h2.write_u32(0x1234_5678);
            h2.write_bytes(&payload);
            h2.write_bool(true);
            let got2 = h2.finish().0;

            let mut expected2 = blake3::Hasher::new();
            expected2.update(&3u64.to_le_bytes());
            expected2.update(&[0xAA]);
            expected2.update(&payload);
            expected2.update(&0x1234_5678u32.to_le_bytes());
            expected2.update(&payload);
            expected2.update(&[1u8]);
            assert_eq!(got2, expected2.finalize(), "mixed write mismatch at size={size}");
        }
    }
}
