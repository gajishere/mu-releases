//! Persistent LRU cache of `Entity<TextViewState>` and preprocessed Markdown text.
//!
//! Replaces ephemeral `TextView::markdown` (which uses GPUI's `window.use_keyed_state` and
//! destroys parsed Markdown ASTs + `RETAINED_LAYOUTS` on the very first frame a row scrolls off
//! screen or you switch sessions). Keeping states alive across scroll and session switches:
//! 1. Eliminates synchronous `markdown-rs` re-parsing on the UI thread when scrolling or
//!    returning to long/heavy sessions.
//! 2. Preserves `RETAINED_LAYOUTS` inside `TextViewState` so paragraphs stay shaped/wrapped.
//! 3. Caches `linkify_for_dir` (including filesystem `stat` avoidance) + `math::prepare` so
//!    unchanged prose segments do zero string scanning and zero allocations per frame.
//! 4. Shares a single static `MarkdownExtensions` (with `InlineMath` + `BlockMath`) so
//!    `set_markdown_extensions` hits its O(1) revision equality fast path instead of rebuilding
//!    closures and re-parsing on first mount.

use std::collections::HashMap;
use std::sync::OnceLock;

use gpui_kit::{
    AppContext as _, Context, Entity, SharedString,
    component::text::{MarkdownExtensions, TextViewState},
};

use super::{MuApp, chat_actions};

/// Maximum persistent `TextViewState` entities kept warm across sessions and scrollback.
const POOL_CAPACITY: usize = 320;

/// Shared static Markdown extensions with LaTeX math plugins registered once.
pub(super) fn math_markdown_extensions() -> MarkdownExtensions {
    static EXT: OnceLock<MarkdownExtensions> = OnceLock::new();
    EXT.get_or_init(|| {
        MarkdownExtensions::default()
            .plugin(crate::ui::math::InlineMath)
            .plugin(crate::ui::math::BlockMath)
    })
    .clone()
}

/// Fast 64-bit FNV-1a hash for prose change detection.
#[inline]
fn hash_bytes(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn prepare_markdown(raw: &str, working_dir: Option<&str>, with_math: bool) -> SharedString {
    let linked: std::borrow::Cow<'_, str> = match working_dir {
        Some(wd) if !wd.is_empty() && raw.contains('.') => {
            std::borrow::Cow::Owned(chat_actions::linkify_for_dir(raw, wd))
        }
        _ => std::borrow::Cow::Borrowed(raw),
    };
    if with_math {
        match crate::ui::math::prepare(&linked) {
            std::borrow::Cow::Borrowed(_) => SharedString::from(linked.into_owned()),
            std::borrow::Cow::Owned(s) => SharedString::from(s),
        }
    } else {
        SharedString::from(linked.into_owned())
    }
}

struct CachedMarkdownEntry {
    state: Entity<TextViewState>,
    raw_len: usize,
    raw_hash: u64,
    working_dir: String,
    with_math: bool,
    has_math: bool,
    last_used: u64,
}

#[derive(Default)]
pub(super) struct MarkdownViewPool {
    entries: HashMap<String, CachedMarkdownEntry>,
    clock: u64,
}

impl MarkdownViewPool {
    pub(super) fn new() -> Self {
        Self {
            entries: HashMap::with_capacity(64),
            clock: 0,
        }
    }

    /// Returns `(state, needs_math_extensions)` for `key`, updating its prepared text ONLY
    /// when `raw`, `working_dir`, or `with_math` actually changed.
    pub(super) fn get_or_update(
        &mut self,
        key: &str,
        raw: &str,
        working_dir: Option<&str>,
        with_math: bool,
        cx: &mut Context<MuApp>,
    ) -> (Entity<TextViewState>, bool) {
        let raw_len = raw.len();
        let raw_hash = hash_bytes(raw.as_bytes());
        let wd = working_dir.unwrap_or("");
        self.clock = self.clock.wrapping_add(1);
        let now = self.clock;

        if let Some(entry) = self.entries.get_mut(key) {
            entry.last_used = now;
            if entry.raw_len == raw_len
                && entry.raw_hash == raw_hash
                && entry.working_dir == wd
                && entry.with_math == with_math
            {
                return (entry.state.clone(), entry.has_math);
            }
            let prepared = prepare_markdown(raw, working_dir, with_math);
            let has_math = with_math && prepared.contains('$');
            entry.raw_len = raw_len;
            entry.raw_hash = raw_hash;
            if entry.working_dir != wd {
                entry.working_dir.clear();
                entry.working_dir.push_str(wd);
            }
            entry.with_math = with_math;
            entry.has_math = has_math;
            entry.state.update(cx, |state, cx| {
                state.set_text(prepared.as_str(), cx);
            });
            return (entry.state.clone(), has_math);
        }

        if self.entries.len() >= POOL_CAPACITY
            && let Some(oldest_key) = self
                .entries
                .iter()
                .min_by_key(|(_, e)| e.last_used)
                .map(|(k, _)| k.clone())
        {
            self.entries.remove(&oldest_key);
        }

        let prepared = prepare_markdown(raw, working_dir, with_math);
        let has_math = with_math && prepared.contains('$');
        let state = cx.new(|cx| TextViewState::markdown(prepared.as_str(), cx));
        self.entries.insert(
            key.to_string(),
            CachedMarkdownEntry {
                state: state.clone(),
                raw_len,
                raw_hash,
                working_dir: wd.to_string(),
                with_math,
                has_math,
                last_used: now,
            },
        );
        (state, has_math)
    }

    /// Drops cached states belonging to a deleted session.
    pub(super) fn forget_session(&mut self, session_id: &str) {
        let md_prefix = format!("md-{session_id}-");
        let res_prefix = format!("research-live-{session_id}");
        let rep_prefix = format!("research-reply-{session_id}");
        self.entries.retain(|k, _| {
            !k.starts_with(&md_prefix) && k != &res_prefix && k != &rep_prefix
        });
    }
}
