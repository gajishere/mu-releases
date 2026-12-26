use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::{
    AnimationExt as _,
    AnyElement, ClickEvent, ClipboardItem, MouseMoveEvent, Context, Div, ElementId, HighlightStyle, Hsla,
    InteractiveElement as _, IntoElement, KeyDownEvent, KeyUpEvent, MouseButton, MouseDownEvent,
    ParentElement as _, Pixels, Rgba, ScrollEvent, ScrollHandle, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled, StyledText, Window,
    component::{StyledExt as _, scroll::ScrollableElement as _, tooltip::Tooltip},
    canvas, div, point, prelude::FluentBuilder as _, px, svg,
};

use super::MuApp;
use crate::config::{AnimationFeel, FontScale, UiDensity};
use crate::model::{
    AgentRoleKind, ApprovalRequest, FlightEntry, MarkdownSegment, is_delegated_turn,
    split_markdown_code_blocks,
};
use crate::ui::a11y::{
    ArmedKeyPress, a11y_button, approval_controls_interactive, record_approval_key_down,
    should_resolve_approval_key_up,
};
use crate::ui::highlight::{CachedLine, CachedSpan, cached_tokenize_block, token_color};
use crate::ui::layout::BASE_TRANSCRIPT_TURN_GAP_PX;
use crate::ui::live_layer::{cover, pulse_dot_glow, scene_pulse};
use crate::ui::motion::{FRAME_INTERVAL_60_FPS, RefreshPolicy};
use crate::ui::palette::OledPalette;
use crate::ui::primitives::{ButtonVariant, action_button, chrome_pill};
use crate::ui::transcript_nav::{
    APPROVAL_CMD_LINE_HEIGHT_PX, APPROVAL_CMD_MAX_HEIGHT_PX, AUTO_FOLLOW_THRESHOLD_PX,
    ApprovalButton, ArmedButtonPress, HEIGHT_CHANGE_EPS_PX, SHOW_EARLIER_CHROME_STRIDE_PX,
    TRANSCRIPT_CONTENT_PAD_TOP_PX, TranscriptHeightIndex, VIRTUAL_OVERSCAN_PX, ViewportAnchor,
    VirtualTranscriptPlan, WindowRect, apply_turn_fold_toggle, approval_arm_remaining,
    approval_bounds_changed, approval_command_box_layout, clear_fold_for_approval_host,
    clear_turn_fold_state_for_session, clear_turn_fold_state_from,
    compute_target_scroll_y_for_card, count_code_lines, decide_streaming_auto_follow,
    find_approval_host_turn, find_approval_host_turn_with_newest,
    NAV_TOP_PADDING_PX, find_earlier_prompt_index, find_later_prompt_index, rail_preview,
    format_tool_call_count, interpolate_scroll_y,
    is_approval_armed, is_near_bottom, is_turn_effectively_folded_with_newest, is_turn_foldable,
    is_turn_foldable_with_newest, newest_turn_index, next_auto_follow_after_pointer_release,
    next_auto_follow_after_scroll, reconcile_approval_arm_entries, record_approval_mouse_down,
    scroll_anchor_delta_for_measurement, should_animate_scroll, should_resolve_approval_mouse_up,
    should_show_approval_sticky_notice, show_decision_nav_button, show_latest_nav_button,
    slice_first_n_lines, split_approval_command_lines, summarize_turn_for_fold,
};

#[derive(Debug, Clone)]
struct MeasuredApprovalCard {
    request_id: String,
    content_top: f32,
    content_bottom: f32,
    buttons_bounds: Option<(f32, f32)>,
}

/// Frame-level transcript metadata computed once per frame so per-row rendering stays O(1).
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct TranscriptFrameContext {
    pub newest_turn_idx: Option<usize>,
    pub approval_host_turn: Option<usize>,
    pub latest_lead_turn_idx: Option<usize>,
}

#[derive(Debug, Default)]
struct TranscriptLayoutMetrics {
    session_id: String,
    height_index: TranscriptHeightIndex,
    measured_show_earlier_h: Option<f32>,
    last_viewport_width: Option<f32>,
    last_density: Option<UiDensity>,
    last_font_scale: Option<FontScale>,
    pending_anchor_delta: f32,
    pending_replan: bool,
    anchor_flush_scheduled: bool,
    last_plan: Option<VirtualTranscriptPlan>,
    earlier_prompt_cache: Option<(usize, usize, usize, Option<usize>)>,
    latest_lead_turn_cache: Option<(usize, Option<usize>)>,
    prompt_indices_cache: Option<(usize, usize, Vec<usize>)>,
    approval_card: Option<MeasuredApprovalCard>,
    last_rendered_sticky_notice: bool,
    /// Row heights of the sessions shown before, so going back mounts only the rows in view.
    left_heights: HashMap<String, SavedHeights>,
    /// Number of rows at the last plan; `None` while the session ran, as its rows still change.
    settled_rows: Option<usize>,
    /// The heights come from `left_heights` and have not been checked yet.
    restored: bool,
}

/// Row heights and the width and text settings they were measured at.
#[derive(Debug, Default)]
struct SavedHeights {
    index: TranscriptHeightIndex,
    width: Option<f32>,
    density: Option<UiDensity>,
    font_scale: Option<FontScale>,
    rows: usize,
}

impl TranscriptLayoutMetrics {
    fn reset_for_session(&mut self, session_id: String) {
        let index = std::mem::take(&mut self.height_index);
        let left_id = std::mem::replace(&mut self.session_id, session_id);
        if let Some(rows) = self.settled_rows.take().filter(|_| !left_id.is_empty()) {
            let left = SavedHeights {
                index,
                width: self.last_viewport_width,
                density: self.last_density,
                font_scale: self.last_font_scale,
                rows,
            };
            self.left_heights.insert(left_id, left);
        }
        self.restored = false;
        // The next plan clears these heights if the width or text settings differ by then.
        if let Some(back) = self.left_heights.remove(&self.session_id) {
            self.height_index = back.index;
            self.last_viewport_width = back.width;
            self.last_density = back.density;
            self.last_font_scale = back.font_scale;
            self.settled_rows = Some(back.rows);
            self.restored = true;
        }
        self.measured_show_earlier_h = None;
        self.pending_anchor_delta = 0.0;
        self.pending_replan = false;
        self.anchor_flush_scheduled = false;
        self.last_plan = None;
        self.earlier_prompt_cache = None;
        self.latest_lead_turn_cache = None;
        self.prompt_indices_cache = None;
        self.approval_card = None;
        self.last_rendered_sticky_notice = false;
    }
}

#[derive(Debug, Default)]
struct ApprovalArmTracker {
    armed_from: HashMap<(String, String), Instant>,
    scheduled_for: Option<(String, String, Instant)>,
    timer_gen: u64,
    last_window_bounds: Option<((String, String), WindowRect)>,
    pressed_button: Option<ArmedButtonPress>,
    pressed_key: Option<ArmedKeyPress>,
    card_rendered_last_frame: bool,
}

/// Pointer over the message rail: `pointer_y` (from the rail's top) drives the lens and the
/// preview; `epoch` restarts the grow/settle animation on each enter/leave, and `leaving_from`
/// is where the pointer left, so the ticks settle back from the lens they showed.
#[derive(Debug, Default)]
struct RailPointer {
    pointer_y: Option<f32>,
    leaving_from: Option<f32>,
    epoch: u64,
}

/// Encapsulates per-session turn folding, streaming auto-follow, smooth programmatic scroll
/// navigation, and approval card visibility/arming tracking so `MuApp` only needs a single field.
pub(crate) struct TranscriptController {
    pub(super) folded_turns: RefCell<HashSet<String>>,
    pub(super) auto_follow_enabled: bool,
    pending_auto_follow: bool,
    /// Set by a jump to the bottom: every frame stays there until the user scrolls or clicks in
    /// the chat, because rows measured after the jump change its length.
    hold_bottom: bool,
    scroll_anim_gen: u64,
    pub(super) scroll_anim_in_flight: bool,
    pub(super) user_pointer_down: bool,
    layout_metrics: Rc<RefCell<TranscriptLayoutMetrics>>,
    approval_arm: Rc<RefCell<ApprovalArmTracker>>,
    approval_cmd_scroll: RefCell<Option<(String, ScrollHandle)>>,
    /// Measured heights of rendered segments inside the active streaming turn (`(turn_key, seg_i -> h)`),
    /// allowing off-screen earlier segments of long streaming responses to collapse to an exact spacer.
    pub(super) streaming_seg_heights: Rc<RefCell<(String, HashMap<usize, f32>)>>,
    /// Pointer state of the message rail (its lens and preview).
    rail: RailPointer,
}

impl TranscriptController {
    pub(super) fn rail_cache_bits(&self) -> (u64, u32, u32) {
        (
            self.rail.epoch,
            self.rail.pointer_y.map_or(0, f32::to_bits),
            self.rail.leaving_from.map_or(0, f32::to_bits),
        )
    }
}

impl TranscriptController {
    pub fn new() -> Self {
        Self {
            folded_turns: RefCell::new(HashSet::new()),
            auto_follow_enabled: true,
            pending_auto_follow: false,
            hold_bottom: false,
            scroll_anim_gen: 0,
            scroll_anim_in_flight: false,
            user_pointer_down: false,
            layout_metrics: Rc::new(RefCell::new(TranscriptLayoutMetrics::default())),
            approval_arm: Rc::new(RefCell::new(ApprovalArmTracker::default())),
            approval_cmd_scroll: RefCell::new(None),
            streaming_seg_heights: Rc::new(RefCell::new((String::new(), HashMap::new()))),
            rail: RailPointer::default(),
        }
    }

    fn approval_cmd_scroll_handle(&self, key: &str) -> ScrollHandle {
        let mut slot = self.approval_cmd_scroll.borrow_mut();
        if let Some((cached_key, handle)) = slot.as_ref()
            && cached_key == key
        {
            return handle.clone();
        }
        let handle = ScrollHandle::new();
        *slot = Some((key.to_string(), handle.clone()));
        handle
    }

    fn next_scroll_anim_gen(&mut self) -> u64 {
        self.hold_bottom = false;
        self.scroll_anim_gen = self.scroll_anim_gen.wrapping_add(1);
        self.scroll_anim_gen
    }

    fn cancel_scroll_anim(&mut self) {
        self.next_scroll_anim_gen();
        self.scroll_anim_in_flight = false;
    }
}

fn approval_action_button(
    id: ElementId,
    p: &OledPalette,
    variant: ButtonVariant,
    label: &'static str,
    aria_label: &'static str,
    font_size: Pixels,
    armed: bool,
    interactive: bool,
) -> Stateful<Div> {
    let aria_desc = if armed {
        "Press Enter or Space to activate"
    } else {
        "Waiting briefly before activation is armed"
    };
    let btn = if armed {
        action_button(id, p, variant, label, font_size, crate::ui::palette::corner(5.))
    } else {
        let (bg, fg, border) = match variant {
            ButtonVariant::Primary => (p.ink_1, p.bg_0, None),
            ButtonVariant::Secondary => (p.bg_2, p.ink_1, Some(p.line_strong)),
            ButtonVariant::AccentSoft => (p.signal_soft, p.signal_soft_fg, Some(p.signal)),
            ButtonVariant::Ghost => (p.bg_0, p.ink_2, None),
            ButtonVariant::Danger => (p.diff_del_bg, p.diff_del_fg, Some(p.signal)),
        };
        let mut btn = div()
            .id(id)
            .flex_shrink_0()
            .px(px(9.))
            .py(px(4.))
            .rounded(crate::ui::palette::corner(5.))
            .bg(bg)
            .opacity(0.45)
            .flex()
            .items_center()
            .justify_center()
            .gap_1p5()
            .cursor_default();
        if let Some(bc) = border {
            btn = btn.border_1().border_color(bc);
        }
        btn.child(
            div()
                .text_size(font_size)
                .font_medium()
                .text_color(fg)
                .child(label),
        )
    };
    a11y_button(btn, p.signal, aria_label, interactive).aria_description(aria_desc)
}

fn srgb_channel_to_linear(c: f32) -> f32 {
    if c <= 0.03928 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn relative_luminance(c: Rgba) -> f32 {
    0.2126 * srgb_channel_to_linear(c.r)
        + 0.7152 * srgb_channel_to_linear(c.g)
        + 0.0722 * srgb_channel_to_linear(c.b)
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

fn wcag_contrast(a: Rgba, b: Rgba) -> f32 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// Legible foreground ink (>= 4.5:1) for labels on accent-tinted surfaces across all 4 Mu themes.
fn transcript_accent_ink(p: &OledPalette) -> Rgba {
    let tinted_bg_0 = blend_over(p.signal_soft, p.bg_0);
    let tinted_bg_1 = blend_over(p.signal_soft, p.bg_1);
    let tinted_bg_2 = blend_over(p.signal_soft, p.bg_2);
    if wcag_contrast(p.signal, tinted_bg_0) >= 4.5
        && wcag_contrast(p.signal, tinted_bg_1) >= 4.5
        && wcag_contrast(p.signal, tinted_bg_2) >= 4.5
    {
        p.signal
    } else {
        p.ink_1
    }
}

/// Legible badge `(background, foreground)` for the inline approval pending / dangerous state
/// across all 4 surface themes (Void, Obsidian, Midnight, Paper).
fn approval_pending_badge_colors(p: &OledPalette, dangerous: bool) -> (Rgba, Rgba) {
    if dangerous {
        (p.diff_del_bg, p.diff_del_fg)
    } else {
        (p.warn_bg, p.warn_fg)
    }
}

/// Finished code blocks longer than this many lines start collapsed.
pub(super) const CODE_FOLD_LINE_THRESHOLD: usize = 24;

/// Number of preview lines shown when a long code block is collapsed.
pub(super) const CODE_COLLAPSED_PREVIEW_LINES: usize = 6;

pub(super) fn code_block_key(session_id: &str, entry_idx: usize, seg_idx: usize) -> String {
    format!("code-{session_id}-{entry_idx}-{seg_idx}")
}

/// Blocks longer than `CODE_FOLD_LINE_THRESHOLD` start collapsed when first seen
/// already finished; blocks that are streaming stay expanded.
pub(super) fn should_default_collapse(line_count: usize, streaming: bool) -> bool {
    !streaming && line_count > CODE_FOLD_LINE_THRESHOLD
}

/// Resolve whether a code block is currently folded.
/// Explicit user toggles (and streaming-seen long blocks) are stored in `code_folded`
/// as `"f:<key>"` (folded) or `"e:<key>"` (expanded) so a long block rendered while
/// streaming does not snap shut when the turn finishes, and manual choices survive
/// re-renders, streaming completion, and later messages.
pub(super) fn resolve_code_block_folded(
    code_folded: &mut HashSet<String>,
    block_key: &str,
    line_count: usize,
    streaming: bool,
) -> bool {
    if !code_folded.is_empty() {
        let f_key = format!("f:{block_key}");
        if code_folded.contains(&f_key) {
            return true;
        }
        let e_key = format!("e:{block_key}");
        if code_folded.contains(&e_key) {
            return false;
        }
        if streaming {
            if line_count > CODE_FOLD_LINE_THRESHOLD {
                code_folded.insert(e_key);
            }
            return false;
        }
        return should_default_collapse(line_count, false);
    }
    if streaming {
        if line_count > CODE_FOLD_LINE_THRESHOLD {
            code_folded.insert(format!("e:{block_key}"));
        }
        return false;
    }
    should_default_collapse(line_count, false)
}

pub(super) fn toggle_code_block_folded(
    code_folded: &mut HashSet<String>,
    block_key: &str,
    currently_folded: bool,
) {
    let f_key = format!("f:{block_key}");
    let e_key = format!("e:{block_key}");
    if currently_folded {
        code_folded.remove(&f_key);
        code_folded.insert(e_key);
    } else {
        code_folded.remove(&e_key);
        code_folded.insert(f_key);
    }
}

fn key_matches_truncated_range(raw_key: &str, session_id: &str, from_entry_idx: usize) -> bool {
    let key = raw_key
        .strip_prefix("f:")
        .or_else(|| raw_key.strip_prefix("e:"))
        .unwrap_or(raw_key);
    let prefix = format!("code-{session_id}-");
    let Some(rest) = key.strip_prefix(&prefix) else {
        return false;
    };
    let Some((entry_str, _seg_str)) = rest.split_once('-') else {
        return false;
    };
    entry_str
        .parse::<usize>()
        .is_ok_and(|idx| idx >= from_entry_idx)
}

pub(super) fn clear_code_block_state_from(
    code_folded: &mut HashSet<String>,
    copied_code_key: &mut Option<String>,
    session_id: &str,
    from_entry_idx: usize,
) {
    code_folded.retain(|k| !key_matches_truncated_range(k, session_id, from_entry_idx));
    if copied_code_key
        .as_deref()
        .is_some_and(|k| key_matches_truncated_range(k, session_id, from_entry_idx))
    {
        *copied_code_key = None;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InlineDiffKind {
    Header,
    Added,
    Removed,
    Context,
}

fn classify_diff_line(line: &str) -> (InlineDiffKind, &str) {
    if line.starts_with("+++ ") || line.starts_with("--- ") || line.starts_with("@@ ") {
        (InlineDiffKind::Header, line)
    } else if let Some(rest) = line.strip_prefix('+') {
        (InlineDiffKind::Added, rest)
    } else if let Some(rest) = line.strip_prefix('-') {
        (InlineDiffKind::Removed, rest)
    } else {
        (InlineDiffKind::Context, line)
    }
}

/// Merge adjacent spans that resolve to the same color into single contiguous runs.
fn merge_color_runs(spans: &[CachedSpan], p: &OledPalette) -> Vec<(Range<usize>, Rgba)> {
    let mut runs: Vec<(Range<usize>, Rgba)> = Vec::with_capacity(spans.len());
    for span in spans {
        if span.range.is_empty() {
            continue;
        }
        let color = token_color(span.kind, p);
        if let Some((last_range, last_color)) = runs.last_mut()
            && *last_color == color
            && last_range.end == span.range.start
        {
            last_range.end = span.range.end;
            continue;
        }
        runs.push((span.range.clone(), color));
    }
    runs
}

fn palette_syntax_sig(p: &OledPalette) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mix = |h: &mut u64, c: Rgba| {
        for v in [c.r.to_bits(), c.g.to_bits(), c.b.to_bits(), c.a.to_bits()] {
            *h ^= v as u64;
            *h = h.wrapping_mul(0x0100_0000_01b3);
        }
    };
    mix(&mut h, p.ink_1);
    mix(&mut h, p.ink_2);
    mix(&mut h, p.syn_keyword);
    mix(&mut h, p.syn_type);
    mix(&mut h, p.syn_string);
    mix(&mut h, p.syn_number);
    mix(&mut h, p.syn_comment);
    mix(&mut h, p.syn_macro);
    h
}

fn gutter_numbers_block(line_count: usize) -> SharedString {
    static BLOCKS: std::sync::OnceLock<Vec<SharedString>> = std::sync::OnceLock::new();
    let table = BLOCKS.get_or_init(|| {
        let mut out = Vec::with_capacity(256);
        let mut buf = String::with_capacity(1024);
        for n in 1..=256 {
            if n > 1 {
                buf.push('\n');
            }
            use std::fmt::Write as _;
            let _ = write!(&mut buf, "{n}");
            out.push(SharedString::from(buf.clone()));
        }
        out
    });
    let n = line_count.max(1);
    if let Some(s) = table.get(n - 1) {
        return s.clone();
    }
    let mut buf = String::with_capacity(n * 5);
    for i in 1..=n {
        if i > 1 {
            buf.push('\n');
        }
        use std::fmt::Write as _;
        let _ = write!(&mut buf, "{i}");
    }
    SharedString::from(buf)
}

#[derive(Clone)]
struct RenderedCodeCacheEntry {
    first_line: SharedString,
    last_line: SharedString,
    text: SharedString,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    last_used: u64,
}

#[derive(Default)]
struct RenderedCodeCache {
    entries: HashMap<(usize, usize, u64), RenderedCodeCacheEntry>,
    clock: u64,
}

thread_local! {
    static RENDERED_CODE_CACHE: RefCell<RenderedCodeCache> = RefCell::new(RenderedCodeCache::default());
}

fn cached_joined_code(
    lines: &[CachedLine],
    p: &OledPalette,
) -> (SharedString, Vec<(Range<usize>, HighlightStyle)>) {
    let key = (lines.as_ptr() as usize, lines.len(), palette_syntax_sig(p));
    let first_line = &lines[0].text;
    let last_line = &lines[lines.len() - 1].text;
    RENDERED_CODE_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        cache.clock = cache.clock.wrapping_add(1);
        let now = cache.clock;
        if let Some(entry) = cache.entries.get_mut(&key)
            && entry.first_line == *first_line
            && entry.last_line == *last_line
        {
            entry.last_used = now;
            return (entry.text.clone(), entry.highlights.clone());
        }
        let total_bytes: usize = lines.iter().map(|l| l.text.len() + 1).sum();
        let total_spans: usize = lines.iter().map(|l| l.spans.len()).sum();
        let mut joined = String::with_capacity(total_bytes);
        let mut highlights = Vec::with_capacity(total_spans);
        for (idx, line) in lines.iter().enumerate() {
            if idx > 0 {
                joined.push('\n');
            }
            let base = joined.len();
            if line.text.is_empty() {
                joined.push(' ');
            } else {
                joined.push_str(&line.text);
                for (range, color) in merge_color_runs(&line.spans, p) {
                    highlights.push((
                        (base + range.start)..(base + range.end),
                        HighlightStyle::color(Hsla::from(color)),
                    ));
                }
            }
        }
        let text = SharedString::from(joined);
        if cache.entries.len() >= 256
            && let Some(oldest) = cache
                .entries
                .iter()
                .min_by_key(|(_, e)| e.last_used)
                .map(|(k, _)| *k)
        {
            cache.entries.remove(&oldest);
        }
        cache.entries.insert(
            key,
            RenderedCodeCacheEntry {
                first_line: first_line.clone(),
                last_line: last_line.clone(),
                text: text.clone(),
                highlights: highlights.clone(),
                last_used: now,
            },
        );
        (text, highlights)
    })
}

fn render_code_lines(lines: &[CachedLine], p: &OledPalette, code_font: &str) -> gpui_kit::Div {
    let base = div()
        .min_w_full()
        .py_2()
        .px_2p5()
        .font_family(code_font.to_string())
        .text_size(crate::ui::theme::ts(12.))
        .line_height(crate::ui::theme::code_line())
        .text_color(p.ink_1)
        .flex()
        .items_start()
        .gap_2p5()
        .map(|d| crate::ui::theme::letters(d, crate::ui::theme::tokens::Area::Code));

    if lines.is_empty() {
        return base
            .child(
                div()
                    .w(px(28.))
                    .flex_shrink_0()
                    .text_right()
                    .text_size(crate::ui::theme::ts(11.))
                    .line_height(crate::ui::theme::code_line())
                    .text_color(p.ui.line_numbers.unwrap_or(p.ink_3))
                    .child("1"),
            )
            .child(div().whitespace_nowrap().child(" "));
    }

    let gutter = gutter_numbers_block(lines.len());
    let (joined_text, highlights) = cached_joined_code(lines, p);

    let numbers = crate::ui::theme::flag(crate::ui::theme::tokens::Area::Code, crate::ui::theme::tokens::Role::ShowNumbers) != Some(false);
    base.when(numbers, |d| d.child(
        div()
            .w(px(28.))
            .flex_shrink_0()
            .text_right()
            .text_size(crate::ui::theme::ts(11.))
            .line_height(crate::ui::theme::code_line())
            .text_color(p.ui.line_numbers.unwrap_or(p.ink_3))
            .child(gutter),
    ))
    .child(
        div()
            .whitespace_nowrap()
            .line_height(crate::ui::theme::code_line())
            .child(StyledText::new(joined_text).with_highlights(highlights)),
    )
}

impl MuApp {
    pub(super) fn clear_code_state_from(&mut self, session_id: &str, from_entry_idx: usize) {
        clear_code_block_state_from(
            &mut self.code_folded.borrow_mut(),
            &mut self.copied_code_key,
            session_id,
            from_entry_idx,
        );
    }

    pub(super) fn render_code_block(
        &self,
        sid: &str,
        entry_idx: usize,
        seg_i: usize,
        lang: &str,
        code: &str,
        streaming: bool,
        p: &OledPalette,
        code_font: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let _area = crate::ui::theme::enter(crate::ui::theme::tokens::Area::Code);
        let own = self.palette();
        let p = if crate::ui::theme::active() { &own } else { p };
        let block_key = code_block_key(sid, entry_idx, seg_i);
        let is_copied = self.copied_code_key.as_deref() == Some(block_key.as_str());
        let lang_lbl = if lang.is_empty() {
            "code".to_string()
        } else {
            lang.to_string()
        };

        let line_count = count_code_lines(code);
        let is_folded = resolve_code_block_folded(
            &mut self.code_folded.borrow_mut(),
            &block_key,
            line_count,
            streaming,
        );
        let show_preview = is_folded && line_count > CODE_COLLAPSED_PREVIEW_LINES;
        let show_body = !is_folded || show_preview;

        let line_count_label = match line_count {
            0 => None,
            1 => Some("1 line".to_string()),
            n => Some(format!("{n} lines")),
        };

        let header_fold_key = block_key.clone();
        let btn_fold_key = block_key.clone();
        let copy_key = block_key.clone();
        let copy_sid = sid.to_string();
        let copy_notice_lang = lang_lbl.clone();

        let header = div()
            .w_full()
            .px_2p5()
            .py_1p5()
            .bg(p.ui.header.unwrap_or(p.bg_2))
            .rounded_t(crate::ui::palette::corner(7.))
            .when(show_body, |d| d.border_b_1().border_color(p.line))
            .when(!show_body, |d| d.rounded_b(crate::ui::palette::corner(7.)))
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "code-toggle-{block_key}"
                    ))))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            window.prevent_default();
                            toggle_code_block_folded(
                                &mut this.code_folded.borrow_mut(),
                                &header_fold_key,
                                is_folded,
                            );
                            cx.notify();
                        }),
                    )
                    .child(
                        svg()
                            .path(if is_folded {
                                "icons/chevron-right.svg"
                            } else {
                                "icons/chevron-down.svg"
                            })
                            .size(px(12.))
                            .text_color(p.ink_3),
                    )
                    .child(
                        div()
                            .px(px(6.))
                            .py(px(1.5))
                            .rounded(crate::ui::palette::corner(4.))
                            .bg(p.bg_3)
                            .text_size(crate::ui::theme::ts(10.5))
                            .font_medium()
                            .text_color(p.ink_2)
                            .child(lang_lbl),
                    )
                    .when_some(line_count_label, |d, label| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .text_size(crate::ui::theme::ts(11.))
                                .text_color(p.ink_3)
                                .child(if is_folded && !show_preview {
                                    format!("{label} · collapsed")
                                } else {
                                    label
                                }),
                        )
                    }),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .id(ElementId::Name(SharedString::from(format!(
                                "fold-btn-{block_key}"
                            ))))
                            .px(px(7.))
                            .py(px(2.5))
                            .rounded(crate::ui::palette::corner(5.))
                            .cursor_pointer()
                            .text_size(crate::ui::theme::ts(11.))
                            .font_medium()
                            .text_color(p.ink_2)
                            .hover(|s| s.bg(p.hover).text_color(p.ink_1))
                            .active(|s| crate::ui::theme::press(s, 0.76))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, window, cx| {
                                    window.prevent_default();
                                    cx.stop_propagation();
                                    toggle_code_block_folded(
                                        &mut this.code_folded.borrow_mut(),
                                        &btn_fold_key,
                                        is_folded,
                                    );
                                    cx.notify();
                                }),
                            )
                            .child(if is_folded { "Expand" } else { "Collapse" }),
                    )
                    .child(
                        div()
                            .id(ElementId::Name(SharedString::from(format!(
                                "copy-{block_key}"
                            ))))
                            .px(px(8.))
                            .py(px(2.5))
                            .rounded(crate::ui::palette::corner(5.))
                            .bg(if is_copied { p.signal_soft } else { p.bg_3 })
                            .border_1()
                            .border_color(if is_copied { p.signal } else { p.line_strong })
                            .flex()
                            .items_center()
                            .gap_1()
                            .cursor_pointer()
                            .hover(|s| s.bg(p.hover))
                            .active(|s| crate::ui::theme::press(s, 0.76))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, window, cx| {
                                    window.prevent_default();
                                    cx.stop_propagation();
                                    // Read code at click time instead of cloning every frame.
                                    let sess = this.active_session();
                                    if sess.id != copy_sid {
                                        return;
                                    }
                                    let copy_payload = match sess.entries.get(entry_idx) {
                                        Some(FlightEntry::AgentTurn {
                                            body,
                                            parsed_segments,
                                            parsed_body_len,
                                            ..
                                        }) => {
                                            if *parsed_body_len == body.len() {
                                                match parsed_segments.get(seg_i) {
                                                    Some(MarkdownSegment::CodeBlock { code, .. }) => {
                                                        Some(code.clone())
                                                    }
                                                    _ => None,
                                                }
                                            } else {
                                                match split_markdown_code_blocks(body)
                                                    .into_iter()
                                                    .nth(seg_i)
                                                {
                                                    Some(MarkdownSegment::CodeBlock { code, .. }) => {
                                                        Some(code)
                                                    }
                                                    _ => None,
                                                }
                                            }
                                        }
                                        _ => None,
                                    };
                                    if let Some(copy_payload) = copy_payload {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            copy_payload,
                                        ));
                                        this.copied_code_key = Some(copy_key.clone());
                                        this.status_notice =
                                            Some(format!("Copied {copy_notice_lang} snippet"));
                                        let key = copy_key.clone();
                                        cx.spawn(async move |weak, cx| {
                                            cx.background_executor()
                                                .timer(std::time::Duration::from_millis(1500))
                                                .await;
                                            let _ = weak.update(cx, |this, cx| {
                                                if this.copied_code_key.as_deref() == Some(key.as_str()) {
                                                    this.copied_code_key = None;
                                                    cx.notify();
                                                }
                                            });
                                        })
                                        .detach();
                                        cx.notify();
                                    }
                                }),
                            )
                            .child(
                                svg()
                                    .path(if is_copied {
                                        "icons/check.svg"
                                    } else {
                                        "icons/copy.svg"
                                    })
                                    .size(px(11.5))
                                    .text_color(if is_copied { p.signal } else { p.ink_2 }),
                            )
                            .child(
                                div()
                                    .text_size(crate::ui::theme::ts(11.))
                                    .font_medium()
                                    .text_color(if is_copied { p.signal } else { p.ink_2 })
                                    .child(if is_copied { "Copied" } else { "Copy" }),
                            ),
                    ),
            );

        let mut card = div()
            .w_full()
            .min_w_0()
            .my_1()
            .rounded(crate::ui::palette::corner(8.))
            .bg(p.bg_1)
            .border_1()
            .border_color(p.line_strong)
            .relative()
            .map(|d| crate::ui::theme::skin(d, crate::ui::theme::tokens::Area::Code))
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(header);

        if show_body {
            // Only tokenize the 6-line preview slice when collapsed so large finished code
            // blocks avoid full-buffer hashing and tokenization until expanded.
            let tokenized = if show_preview {
                let preview_slice = slice_first_n_lines(code, CODE_COLLAPSED_PREVIEW_LINES);
                let preview_key = format!("{block_key}:p{CODE_COLLAPSED_PREVIEW_LINES}");
                cached_tokenize_block(&preview_key, lang, preview_slice)
            } else {
                cached_tokenize_block(&block_key, lang, code)
            };
            let visible_lines: &[CachedLine] = if show_preview {
                let n = tokenized.len().min(CODE_COLLAPSED_PREVIEW_LINES);
                &tokenized[..n]
            } else {
                &tokenized[..]
            };

            card = card.child(
                div()
                    .w_full()
                    .min_w_0()
                    .overflow_x_scrollbar()
                    .id(ElementId::Name(SharedString::from(format!(
                        "code-scroll-{block_key}"
                    ))))
                    .child(render_code_lines(visible_lines, p, code_font)),
            );

            if show_preview {
                let remaining = line_count - CODE_COLLAPSED_PREVIEW_LINES;
                let more_fold_key = block_key.clone();
                card = card.child(
                    div()
                        .id(ElementId::Name(SharedString::from(format!(
                            "code-more-{block_key}"
                        ))))
                        .w_full()
                        .px_2p5()
                        .py_1p5()
                        .bg(p.bg_2)
                        .rounded_b(crate::ui::palette::corner(7.))
                        .border_t_1()
                        .border_color(p.line)
                        .flex()
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .hover(|s| s.bg(p.hover))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                window.prevent_default();
                                toggle_code_block_folded(
                                    &mut this.code_folded.borrow_mut(),
                                    &more_fold_key,
                                    true,
                                );
                                cx.notify();
                            }),
                        )
                        .child(
                            div()
                                .text_size(crate::ui::theme::ts(11.))
                                .text_color(p.ink_3)
                                .child(format!(
                                    "{remaining} more {}",
                                    if remaining == 1 { "line" } else { "lines" }
                                )),
                        )
                        .child(
                            div()
                                .text_size(crate::ui::theme::ts(11.))
                                .font_medium()
                                .text_color(p.ink_2)
                                .child("Expand"),
                        ),
                );
            }
        }

        card.into_any_element()
    }

    pub(super) fn render_inline_diff(
        &self,
        tool_id: &str,
        lines: &[String],
        p: &OledPalette,
    ) -> AnyElement {
        let code_font = self.appearance().code_font.clone();
        let mut rows = div()
            .min_w_full()
            .py_1p5()
            .font_family(code_font)
            .text_size(crate::ui::theme::ts(11.5))
            .line_height(px(18.))
            .flex()
            .flex_col();

        for line in lines {
            let (kind, text) = classify_diff_line(line);
            let (row_bg, gutter, gutter_fg, text_fg, is_header) = match kind {
                InlineDiffKind::Header => (Some(p.bg_2), "", p.ink_3, p.ink_3, true),
                InlineDiffKind::Added => {
                    (Some(p.diff_add_bg), "+", p.diff_add_fg, p.diff_add_fg, false)
                }
                InlineDiffKind::Removed => {
                    (Some(p.diff_del_bg), "-", p.diff_del_fg, p.diff_del_fg, false)
                }
                InlineDiffKind::Context => (None, " ", p.ink_3, p.ink_2, false),
            };
            let display = if text.is_empty() {
                " ".to_string()
            } else {
                text.to_string()
            };

            let row = if is_header {
                div()
                    .w_full()
                    .px_2p5()
                    .py(px(1.))
                    .when_some(row_bg, |d, bg| d.bg(bg))
                    .font_medium()
                    .text_color(text_fg)
                    .whitespace_nowrap()
                    .child(display)
            } else {
                div()
                    .w_full()
                    .px_2p5()
                    .when_some(row_bg, |d, bg| d.bg(bg))
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .w(px(14.))
                            .flex_shrink_0()
                            .text_center()
                            .font_semibold()
                            .text_color(gutter_fg)
                            .child(gutter),
                    )
                    .child(div().text_color(text_fg).whitespace_nowrap().child(display))
            };

            rows = rows.child(row);
        }

        div()
            .w_full()
            .min_w_0()
            .bg(p.bg_0)
            .border_t_1()
            .border_color(p.line)
            .overflow_x_scrollbar()
            .id(ElementId::Name(SharedString::from(format!(
                "diff-scroll-{tool_id}"
            ))))
            .child(rows)
            .into_any_element()
    }

    pub(super) fn clear_turn_fold_state_from(&mut self, session_id: &str, from_entry_idx: usize) {
        clear_turn_fold_state_from(
            &mut self.transcript.folded_turns.borrow_mut(),
            session_id,
            from_entry_idx,
        );
        let mut m = self.transcript.layout_metrics.borrow_mut();
        if m.session_id == session_id {
            m.height_index.truncate_from(from_entry_idx);
            m.earlier_prompt_cache = None;
            m.latest_lead_turn_cache = None;
            m.prompt_indices_cache = None;
            m.last_plan = None;
            m.pending_anchor_delta = 0.0;
            m.pending_replan = false;
        } else {
            m.left_heights.remove(session_id);
        }
    }

    pub(super) fn clear_approval_arm_state(&self) {
        if self.remote_acting {
            return; // the card being answered is not the one on screen
        }
        let mut arm = self.transcript.approval_arm.borrow_mut();
        arm.armed_from.clear();
        arm.scheduled_for = None;
        arm.last_window_bounds = None;
        arm.pressed_button = None;
        arm.pressed_key = None;
        arm.card_rendered_last_frame = false;
        arm.timer_gen = arm.timer_gen.wrapping_add(1);
    }

    /// The chat column is about to be drawn again: only a card in it counts as shown. A frame that
    /// replays the column keeps the card on screen, so it must not restart the arming delay.
    pub(super) fn begin_approval_card_redraw(&self) {
        self.transcript.approval_arm.borrow_mut().card_rendered_last_frame = false;
    }

    pub(super) fn reconcile_approval_arm_for_render(&self) {
        let sess = self.active_session();
        let active_sid = sess.id.as_str();
        let pending_req_id = if self.review.is_open() {
            None
        } else {
            sess.pending_approval.as_ref().map(|r| r.id.as_str())
        };
        let mut arm = self.transcript.approval_arm.borrow_mut();
        let rendered_prev = arm.card_rendered_last_frame;
        let survived = reconcile_approval_arm_entries(
            &mut arm.armed_from,
            active_sid,
            pending_req_id,
            rendered_prev,
        );
        if !survived {
            if arm.scheduled_for.is_some() {
                arm.timer_gen = arm.timer_gen.wrapping_add(1);
            }
            arm.scheduled_for = None;
            arm.last_window_bounds = None;
            arm.pressed_button = None;
            arm.pressed_key = None;
        }
    }

    pub(super) fn clear_session_transcript_state(&mut self, session_id: &str) {
        clear_turn_fold_state_for_session(
            &mut self.transcript.folded_turns.borrow_mut(),
            session_id,
        );
        {
            let mut arm = self.transcript.approval_arm.borrow_mut();
            arm.armed_from.retain(|(sid, _), _| sid != session_id);
            if arm
                .scheduled_for
                .as_ref()
                .is_some_and(|(sid, _, _)| sid == session_id)
            {
                arm.scheduled_for = None;
                arm.timer_gen = arm.timer_gen.wrapping_add(1);
            }
            if arm
                .last_window_bounds
                .as_ref()
                .is_some_and(|((sid, _), _)| sid == session_id)
            {
                arm.last_window_bounds = None;
            }
            if arm
                .pressed_button
                .as_ref()
                .is_some_and(|p| p.session_id == session_id)
            {
                arm.pressed_button = None;
            }
            if arm
                .pressed_key
                .as_ref()
                .is_some_and(|p| p.press.session_id == session_id)
            {
                arm.pressed_key = None;
            }
        }
        let mut m = self.transcript.layout_metrics.borrow_mut();
        if m.session_id == session_id {
            m.reset_for_session(String::new());
        }
        m.left_heights.remove(session_id);
    }

    pub(super) fn reset_transcript_scroll_for_session_change(&mut self) {
        self.transcript.cancel_scroll_anim();
        self.transcript.auto_follow_enabled = true;
        self.transcript.pending_auto_follow = false;
        self.transcript.user_pointer_down = false;
        self.clear_approval_arm_state();
        let mut m = self.transcript.layout_metrics.borrow_mut();
        m.reset_for_session(String::new());
    }

    pub(super) fn on_transcript_search_reveal(&mut self) {
        self.transcript.cancel_scroll_anim();
        self.transcript.auto_follow_enabled = false;
        self.transcript.pending_auto_follow = false;
        self.transcript.user_pointer_down = false;
        let mut m = self.transcript.layout_metrics.borrow_mut();
        m.pending_anchor_delta = 0.0;
        m.pending_replan = false;
        m.earlier_prompt_cache = None;
    }

    pub(super) fn will_anchor_to_tail(&self, pending_scroll_bottom: bool) -> bool {
        if self.transcript.user_pointer_down {
            return false;
        }
        if pending_scroll_bottom || self.transcript.pending_auto_follow || self.transcript.hold_bottom {
            return true;
        }
        let vp_h: f32 = self.flight_scroll_handle.bounds().size.height.into();
        vp_h <= 1.0 && self.transcript.auto_follow_enabled
    }

    pub(super) fn plan_transcript_viewport(
        &self,
        window_start: usize,
        revealed: bool,
        anchor_to_tail: bool,
    ) -> VirtualTranscriptPlan {
        let sess = self.active_session();
        let total_entries = sess.entries.len();
        let vp_bounds = self.flight_scroll_handle.bounds();
        let vp_w: f32 = vp_bounds.size.width.into();
        let vp_h: f32 = vp_bounds.size.height.into();
        let offset_y: f32 = self.flight_scroll_handle.offset().y.into();
        let density = self.appearance().density;
        let font_scale = self.appearance().font_scale;

        let mut m = self.transcript.layout_metrics.borrow_mut();
        if m.session_id != sess.id {
            m.reset_for_session(sess.id.clone());
        }
        // Rows were added or removed while another session was shown: these heights may belong
        // to other rows now.
        let rows_changed = std::mem::take(&mut m.restored) && m.settled_rows != Some(total_entries);
        m.settled_rows = (!self.is_running()).then_some(total_entries);

        let width_changed = vp_w > 1.0
            && m.last_viewport_width
                .is_some_and(|prev| (prev - vp_w).abs() > 2.0);
        let style_changed = m.last_density != Some(density) || m.last_font_scale != Some(font_scale);
        if width_changed || style_changed || rows_changed {
            m.height_index.clear();
            m.measured_show_earlier_h = None;
            m.pending_anchor_delta = 0.0;
            m.pending_replan = false;
        }
        if vp_w > 1.0 {
            m.last_viewport_width = Some(vp_w);
        }
        m.last_density = Some(density);
        m.last_font_scale = Some(font_scale);

        let header_offset_px = if window_start > 0 {
            TRANSCRIPT_CONTENT_PAD_TOP_PX
                + m.measured_show_earlier_h
                    .map_or(SHOW_EARLIER_CHROME_STRIDE_PX, |h| h + BASE_TRANSCRIPT_TURN_GAP_PX)
        } else {
            TRANSCRIPT_CONTENT_PAD_TOP_PX
        };
        let anchor = if revealed {
            ViewportAnchor::Top
        } else if anchor_to_tail {
            ViewportAnchor::Tail
        } else {
            ViewportAnchor::Offset
        };

        // While actively streaming and pinned to bottom, a tighter overscan avoids re-rendering
        // multiple off-screen heavy turns above the viewport on every token delta.
        let overscan_px = if anchor_to_tail && self.is_running() {
            200.0
        } else {
            VIRTUAL_OVERSCAN_PX
        };
        let plan = m.height_index.plan_viewport(
            window_start,
            total_entries,
            offset_y,
            vp_h,
            header_offset_px,
            overscan_px,
            anchor,
        );
        m.last_plan = Some(plan.clone());
        plan
    }

    pub(super) fn reset_transcript_scroll_for_prompt_submit(&mut self) {
        if self.remote_acting {
            return; // the prompt went to a session that is not on screen
        }
        self.transcript.cancel_scroll_anim();
        self.transcript.auto_follow_enabled = true;
        self.transcript.pending_auto_follow = false;
        self.transcript.user_pointer_down = false;
    }

    pub(super) fn on_transcript_mouse_down(
        &mut self,
        ev: &MouseDownEvent,
        _cx: &mut Context<Self>,
    ) {
        if ev.button != MouseButton::Left {
            return;
        }
        self.transcript.user_pointer_down = true;
        {
            let mut arm = self.transcript.approval_arm.borrow_mut();
            arm.pressed_button = None;
            arm.pressed_key = None;
        }
        self.transcript.cancel_scroll_anim();
        self.transcript.pending_auto_follow = false;
        self.pending_scroll_bottom = false;
    }

    pub(super) fn on_transcript_user_scroll(
        &mut self,
        ev: &ScrollEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.transcript.cancel_scroll_anim();
        let line_height = window.line_height();
        let delta_y: f32 = ev.delta.pixel_delta(line_height).y.into();
        let offset_y: f32 = self.flight_scroll_handle.offset().y.into();
        let max_y: f32 = self.flight_scroll_handle.max_offset().y.into();
        let next_follow = next_auto_follow_after_scroll(offset_y, max_y, delta_y);
        self.transcript.auto_follow_enabled = next_follow;
        if !next_follow {
            self.transcript.pending_auto_follow = false;
            self.pending_scroll_bottom = false;
        }
        cx.notify();
    }

    pub(super) fn on_transcript_mouse_up(&mut self, cx: &mut Context<Self>) {
        self.transcript.user_pointer_down = false;
        {
            let mut arm = self.transcript.approval_arm.borrow_mut();
            arm.pressed_button = None;
            arm.pressed_key = None;
        }
        let offset_y: f32 = self.flight_scroll_handle.offset().y.into();
        let max_y: f32 = self.flight_scroll_handle.max_offset().y.into();
        let next_follow = next_auto_follow_after_pointer_release(offset_y, max_y);
        self.transcript.auto_follow_enabled = next_follow;
        if !next_follow {
            self.transcript.pending_auto_follow = false;
        }
        cx.notify();
    }

    pub(super) fn on_transcript_mouse_up_out(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        {
            let mut arm = self.transcript.approval_arm.borrow_mut();
            arm.pressed_button = None;
            arm.pressed_key = None;
        }
        if !self.transcript.user_pointer_down {
            return;
        }
        self.transcript.user_pointer_down = false;
        // Defer past the bubble phase so the scrollbar's MouseUp handler finishes updating offset.
        let weak = cx.weak_entity();
        window.defer(cx, move |_, cx| {
            let _ = weak.update(cx, |this, cx| {
                if this.transcript.user_pointer_down {
                    return;
                }
                let offset_y: f32 = this.flight_scroll_handle.offset().y.into();
                let max_y: f32 = this.flight_scroll_handle.max_offset().y.into();
                let next_follow = next_auto_follow_after_pointer_release(offset_y, max_y);
                this.transcript.auto_follow_enabled = next_follow;
                if !next_follow {
                    this.transcript.pending_auto_follow = false;
                }
                cx.notify();
            });
        });
    }

    /// Called when streaming/transcript output arrives for `session_id`.
    /// Follows the bottom ONLY when the active session is visible, not being dragged, and near
    /// the bottom (without cancelling an in-flight programmatic scroll animation).
    pub(super) fn note_streaming_output_for_session(&mut self, session_id: &str) {
        if let Some(sess) = self.sessions.iter().find(|s| s.id == session_id)
            && let Some(req) = sess.pending_approval.as_ref()
        {
            let host_turn = find_approval_host_turn(&sess.entries, req);
            clear_fold_for_approval_host(
                &mut self.transcript.folded_turns.borrow_mut(),
                session_id,
                host_turn,
            );
        }

        if self.review.is_open() || self.active_session().id != session_id {
            return;
        }
        let offset_y: f32 = self.flight_scroll_handle.offset().y.into();
        let max_y: f32 = self.flight_scroll_handle.max_offset().y.into();
        let update = decide_streaming_auto_follow(
            self.transcript.auto_follow_enabled,
            self.transcript.scroll_anim_in_flight,
            self.transcript.user_pointer_down,
            offset_y,
            max_y,
        );
        self.transcript.auto_follow_enabled = update.auto_follow_enabled;
        self.transcript.pending_auto_follow = update.queue_follow_scroll;
    }

    /// Applies explicit jump-to-bottom (`pending_scroll_bottom`) or streaming auto-follow
    /// (`pending_auto_follow`) during `Render::render`.
    pub(super) fn apply_pending_transcript_scroll(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending_scroll_bottom {
            if self.transcript.user_pointer_down {
                return;
            }
            self.pending_scroll_bottom = false;
            self.transcript.pending_auto_follow = false;
            self.transcript.auto_follow_enabled = true;
            self.transcript.hold_bottom = true;
            let sid = self.active_session().id.clone();
            self.flight_scroll_handle.scroll_to_bottom();
            let h = self.flight_scroll_handle.clone();
            let weak = cx.weak_entity();
            window.defer(cx, move |_, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if this.active_session().id == sid
                        && !this.review.is_open()
                        && this.transcript.auto_follow_enabled
                        && !this.transcript.user_pointer_down
                    {
                        h.scroll_to_bottom();
                        let max_y = h.max_offset().y;
                        if max_y > px(0.) {
                            h.set_offset(point(px(0.), -max_y));
                        }
                        cx.notify();
                    }
                });
            });
            return;
        }

        if self.transcript.hold_bottom && !self.review.is_open() {
            self.transcript.pending_auto_follow = false;
            self.flight_scroll_handle.scroll_to_bottom();
            return;
        }

        if self.transcript.pending_auto_follow {
            self.transcript.pending_auto_follow = false;
            if self.review.is_open()
                || !self.transcript.auto_follow_enabled
                || self.transcript.user_pointer_down
            {
                return;
            }
            // GPUI's `ScrollHandle::scroll_to_bottom()` is consumed during this frame's prepaint
            // right after layout computes the new `max_offset`, keeping streaming follow to a
            // single render per delta with no deferred `cx.notify()`.
            self.flight_scroll_handle.scroll_to_bottom();
        }
    }

    fn animate_transcript_scroll_to(
        &mut self,
        target_y: f32,
        track_live_bottom: bool,
        cx: &mut Context<Self>,
    ) {
        let anim_gen = self.transcript.next_scroll_anim_gen();
        self.transcript.scroll_anim_in_flight = false;
        let anim_sid = self.active_session().id.clone();
        let animate = should_animate_scroll(
            self.motion().is_reduced(),
            self.appearance().animation_feel == AnimationFeel::Instant,
        );

        let start_y: f32 = self.flight_scroll_handle.offset().y.into();
        let max_y: f32 = self.flight_scroll_handle.max_offset().y.into();
        let clamped_target = if track_live_bottom {
            -max_y.max(0.0)
        } else {
            target_y.clamp(-max_y.max(0.0), 0.0)
        };

        if !animate || (clamped_target - start_y).abs() < 2.0 {
            if track_live_bottom {
                self.flight_scroll_handle.scroll_to_bottom();
                self.transcript.auto_follow_enabled = true;
                self.transcript.hold_bottom = true;
            }
            self.flight_scroll_handle
                .set_offset(point(px(0.), px(clamped_target)));
            cx.notify();
            return;
        }

        self.transcript.scroll_anim_in_flight = true;
        const SCROLL_ANIM_DURATION: Duration = Duration::from_millis(160);
        const NEXT_FRAME_FALLBACK_TIMEOUT: Duration = Duration::from_millis(50);
        let refresh_policy = self.motion().refresh_policy();
        let window_handle = cx.active_window();
        cx.spawn(async move |weak, cx| {
            let start = Instant::now();
            loop {
                match (refresh_policy, window_handle) {
                    (RefreshPolicy::DisplaySync, Some(handle)) => {
                        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
                        let scheduled = handle
                            .update(cx, |_, window, _| {
                                window.on_next_frame(move |_, _| {
                                    let _ = tx.send(());
                                });
                            })
                            .is_ok();
                        if scheduled {
                            let fallback = cx
                                .background_executor()
                                .timer(NEXT_FRAME_FALLBACK_TIMEOUT);
                            tokio::select! {
                                _ = rx => {}
                                _ = fallback => {}
                            }
                        } else {
                            cx.background_executor()
                                .timer(FRAME_INTERVAL_60_FPS)
                                .await;
                        }
                    }
                    _ => {
                        cx.background_executor()
                            .timer(FRAME_INTERVAL_60_FPS)
                            .await;
                    }
                }
                let progress = (start.elapsed().as_secs_f32()
                    / SCROLL_ANIM_DURATION.as_secs_f32())
                .min(1.0);
                let is_last_step = progress >= 1.0;
                let keep_going = weak.update(cx, |this, cx| {
                    if this.transcript.scroll_anim_gen != anim_gen {
                        return false;
                    }
                    if this.review.is_open()
                        || this.active_session().id != anim_sid
                        || this.transcript.user_pointer_down
                    {
                        this.transcript.scroll_anim_in_flight = false;
                        return false;
                    }
                    let current_max_y: f32 = this.flight_scroll_handle.max_offset().y.into();
                    let live_target = if track_live_bottom {
                        -current_max_y.max(0.0)
                    } else {
                        target_y.clamp(-current_max_y.max(0.0), 0.0)
                    };
                    let next_y = interpolate_scroll_y(start_y, live_target, progress);
                    if is_last_step && track_live_bottom {
                        this.flight_scroll_handle.scroll_to_bottom();
                    }
                    this.flight_scroll_handle
                        .set_offset(point(px(0.), px(next_y)));
                    if is_last_step {
                        this.transcript.scroll_anim_in_flight = false;
                        if track_live_bottom {
                            this.transcript.auto_follow_enabled = true;
                            this.transcript.hold_bottom = true;
                        }
                    }
                    cx.notify();
                    true
                });
                if is_last_step || !matches!(keep_going, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn scroll_transcript_to_latest(&mut self, cx: &mut Context<Self>) {
        self.transcript.user_pointer_down = false;
        self.transcript.auto_follow_enabled = true;
        self.transcript.pending_auto_follow = false;
        self.pending_scroll_bottom = false;
        let max_y: f32 = self.flight_scroll_handle.max_offset().y.into();
        self.animate_transcript_scroll_to(-max_y.max(0.0), true, cx);
    }

    pub(super) fn scroll_transcript_to_decision(&mut self, cx: &mut Context<Self>) {
        let sess = self.active_session();
        let Some(req) = sess.pending_approval.as_ref() else {
            return;
        };
        let sid = sess.id.clone();
        let req_id = req.id.clone();
        let max_y: f32 = self.flight_scroll_handle.max_offset().y.into();
        let vp_h: f32 = self.flight_scroll_handle.bounds().size.height.into();

        let measured = {
            let m = self.transcript.layout_metrics.borrow();
            if m.session_id == sid {
                m.approval_card
                    .as_ref()
                    .filter(|c| c.request_id == req_id)
                    .map(|c| (c.content_top, c.content_bottom, c.buttons_bounds))
            } else {
                None
            }
        };

        let (target_y, track_bottom) = match measured {
            Some((top, bottom, buttons_bounds)) => {
                let target =
                    compute_target_scroll_y_for_card(top, bottom, buttons_bounds, vp_h, max_y);
                (target, false)
            }
            None => (-max_y.max(0.0), true),
        };
        self.transcript.user_pointer_down = false;
        self.transcript.auto_follow_enabled =
            track_bottom || is_near_bottom(target_y, max_y, AUTO_FOLLOW_THRESHOLD_PX);
        self.transcript.pending_auto_follow = false;
        self.pending_scroll_bottom = false;
        self.animate_transcript_scroll_to(target_y, track_bottom, cx);
    }

    fn schedule_approval_arm_wakeup(
        &self,
        session_id: &str,
        request_id: &str,
        armed_from: Instant,
        cx: &mut Context<Self>,
    ) {
        let now = Instant::now();
        let remaining = approval_arm_remaining(Some(armed_from), now);
        let timer_gen = {
            let mut arm = self.transcript.approval_arm.borrow_mut();
            let target = (session_id.to_string(), request_id.to_string(), armed_from);
            if arm.scheduled_for.as_ref() == Some(&target) {
                return;
            }
            arm.timer_gen = arm.timer_gen.wrapping_add(1);
            arm.scheduled_for = Some(target);
            arm.timer_gen
        };
        let wait = remaining + Duration::from_millis(2);
        let arm_rc = self.transcript.approval_arm.clone();
        cx.spawn(async move |weak, cx| {
            cx.background_executor().timer(wait).await;
            let _ = weak.update(cx, |_, cx| {
                let still_current = arm_rc.borrow().timer_gen == timer_gen;
                if still_current {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn ensure_approval_arm_state(
        &self,
        session_id: &str,
        request_id: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let now = Instant::now();
        let key = (session_id.to_string(), request_id.to_string());
        let since = {
            let mut arm = self.transcript.approval_arm.borrow_mut();
            arm.card_rendered_last_frame = true;
            *arm.armed_from.entry(key).or_insert(now)
        };
        let armed = is_approval_armed(Some(since), now);
        if !armed {
            self.schedule_approval_arm_wakeup(session_id, request_id, since, cx);
        }
        armed
    }

    pub(super) fn is_active_approval_armed(&self, expected_sid: &str, expected_req_id: &str) -> bool {
        let arm = self.transcript.approval_arm.borrow();
        let since = arm
            .armed_from
            .get(&(expected_sid.to_string(), expected_req_id.to_string()))
            .copied();
        is_approval_armed(since, Instant::now())
    }

    fn resolve_approval_button_action(
        &mut self,
        expected_req_id: &str,
        button: ApprovalButton,
        restore_focus_window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        match button {
            ApprovalButton::Deny => self.resolve_approval_if(Some(expected_req_id), false, cx),
            ApprovalButton::Approve => self.resolve_approval_if(Some(expected_req_id), true, cx),
            ApprovalButton::ApproveAndBypass => {
                self.config.safety.bypass_permissions = true;
                self.guard_observe_bypass();
                let _ = self.save_config();
                self.resolve_approval_inner(Some(expected_req_id), true, true, cx);
                self.status_notice = Some("Approved & Bypass Permissions ON".into());
                cx.notify();
            }
        }
        if let Some(window) = restore_focus_window {
            if self.active_session().pending_approval.is_none() && !self.has_modal_overlay_open() {
                self.composer_input.update(cx, |s, cx| s.focus(window, cx));
            } else {
                window.focus(&self.focus_handle, cx);
            }
        }
    }

    fn on_approval_button_mouse_down(
        &self,
        expected_sid: &str,
        expected_req_id: &str,
        button: ApprovalButton,
    ) {
        if !approval_controls_interactive(self.has_modal_overlay_open()) {
            return;
        }
        let armed = self.active_approval_matches(expected_sid, expected_req_id)
            && self.is_active_approval_armed(expected_sid, expected_req_id);
        let mut arm = self.transcript.approval_arm.borrow_mut();
        arm.pressed_key = None;
        arm.pressed_button =
            record_approval_mouse_down(expected_sid, expected_req_id, button, armed);
    }

    fn on_approval_button_mouse_up(
        &mut self,
        expected_sid: &str,
        expected_req_id: &str,
        button: ApprovalButton,
        cx: &mut Context<Self>,
    ) {
        let pressed = self
            .transcript
            .approval_arm
            .borrow_mut()
            .pressed_button
            .take();
        if !approval_controls_interactive(self.has_modal_overlay_open()) {
            return;
        }
        let armed = self.active_approval_matches(expected_sid, expected_req_id)
            && self.is_active_approval_armed(expected_sid, expected_req_id);
        if !should_resolve_approval_mouse_up(
            pressed.as_ref(),
            expected_sid,
            expected_req_id,
            button,
            armed,
        ) {
            return;
        }
        self.resolve_approval_button_action(expected_req_id, button, None, cx);
    }

    fn on_approval_button_key_down(
        &self,
        ev: &KeyDownEvent,
        expected_sid: &str,
        expected_req_id: &str,
        button: ApprovalButton,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let modal_open = self.has_modal_overlay_open();
        let armed = self.active_approval_matches(expected_sid, expected_req_id)
            && self.is_active_approval_armed(expected_sid, expected_req_id);
        if let Some(recorded) = record_approval_key_down(
            expected_sid,
            expected_req_id,
            button,
            &ev.keystroke,
            armed,
            modal_open,
        ) {
            let mut arm = self.transcript.approval_arm.borrow_mut();
            arm.pressed_button = None;
            arm.pressed_key = Some(recorded);
            window.prevent_default();
            cx.stop_propagation();
        } else if crate::ui::a11y::activation_key(&ev.keystroke).is_some() && !modal_open {
            // Unarmed Enter/Space on a focused approval button must be swallowed without recording.
            self.transcript.approval_arm.borrow_mut().pressed_key = None;
            window.prevent_default();
            cx.stop_propagation();
        }
    }

    fn on_approval_button_key_up(
        &mut self,
        ev: &KeyUpEvent,
        expected_sid: &str,
        expected_req_id: &str,
        button: ApprovalButton,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let modal_open = self.has_modal_overlay_open();
        let pressed = self.transcript.approval_arm.borrow_mut().pressed_key.take();
        let armed = self.active_approval_matches(expected_sid, expected_req_id)
            && self.is_active_approval_armed(expected_sid, expected_req_id);
        if should_resolve_approval_key_up(
            pressed.as_ref(),
            expected_sid,
            expected_req_id,
            button,
            &ev.keystroke,
            armed,
            modal_open,
        ) {
            window.prevent_default();
            cx.stop_propagation();
            self.resolve_approval_button_action(expected_req_id, button, Some(window), cx);
        } else if crate::ui::a11y::activation_key(&ev.keystroke).is_some() && !modal_open {
            window.prevent_default();
            cx.stop_propagation();
        }
    }

    pub(super) fn begin_transcript_frame(&self) -> TranscriptFrameContext {
        let sess = self.active_session();
        let sid = &sess.id;
        let entries_len = sess.entries.len();
        let pending_req_id = sess.pending_approval.as_ref().map(|r| r.id.as_str());
        let newest_turn_idx = newest_turn_index(&sess.entries);
        let approval_host_turn = sess
            .pending_approval
            .as_ref()
            .and_then(|req| find_approval_host_turn_with_newest(&sess.entries, newest_turn_idx, req));

        clear_fold_for_approval_host(
            &mut self.transcript.folded_turns.borrow_mut(),
            sid,
            approval_host_turn,
        );

        let need_latest_lead = self
            .activity
            .log(sid)
            .is_none_or(|l| l.is_lead_over());

        let mut m = self.transcript.layout_metrics.borrow_mut();
        if m.session_id != *sid {
            m.reset_for_session(sid.clone());
        } else if m.approval_card.as_ref().map(|c| c.request_id.as_str()) != pending_req_id {
            m.approval_card = None;
        }

        let latest_lead_turn_idx = if need_latest_lead {
            if let Some((cached_len, cached_idx)) = m.latest_lead_turn_cache
                && cached_len == entries_len
            {
                cached_idx
            } else {
                let found = sess.entries.iter().rposition(|e| {
                    matches!(
                        e,
                        FlightEntry::AgentTurn {
                            kind: AgentRoleKind::Lead,
                            ..
                        }
                    ) && !is_delegated_turn(e)
                });
                m.latest_lead_turn_cache = Some((entries_len, found));
                found
            }
        } else {
            None
        };

        TranscriptFrameContext {
            newest_turn_idx,
            approval_host_turn,
            latest_lead_turn_idx,
        }
    }

    pub(super) fn is_turn_foldable_at(&self, idx: usize, frame: TranscriptFrameContext) -> bool {
        is_turn_foldable_with_newest(
            &self.active_session().entries,
            idx,
            frame.newest_turn_idx,
            frame.approval_host_turn,
        )
    }

    pub(super) fn is_turn_folded_at(&self, idx: usize, frame: TranscriptFrameContext) -> bool {
        let folded = self.transcript.folded_turns.borrow();
        if folded.is_empty() {
            return false;
        }
        let sess = self.active_session();
        is_turn_effectively_folded_with_newest(
            &folded,
            &sess.id,
            &sess.entries,
            idx,
            frame.newest_turn_idx,
            frame.approval_host_turn,
        )
    }

    pub(super) fn toggle_turn_fold_at(&mut self, idx: usize, cx: &mut Context<Self>) {
        let (sid, foldable) = {
            let sess = self.active_session();
            let approval_host_turn = sess
                .pending_approval
                .as_ref()
                .and_then(|req| find_approval_host_turn(&sess.entries, req));
            (
                sess.id.clone(),
                is_turn_foldable(&sess.entries, idx, approval_host_turn),
            )
        };
        apply_turn_fold_toggle(
            &mut self.transcript.folded_turns.borrow_mut(),
            &sid,
            idx,
            foldable,
        );
        cx.notify();
    }

    pub(super) fn show_earlier_height_tracker(&self, session_id: String) -> AnyElement {
        let metrics = self.transcript.layout_metrics.clone();
        canvas(
            move |bounds, _, _| {
                let h: f32 = bounds.size.height.into();
                if !h.is_finite() || h <= 0.0 {
                    return;
                }
                let mut m = metrics.borrow_mut();
                if m.session_id == session_id
                    && m.measured_show_earlier_h
                        .is_none_or(|prev| (prev - h).abs() > HEIGHT_CHANGE_EPS_PX)
                {
                    m.measured_show_earlier_h = Some(h);
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
        .size_full()
        .into_any_element()
    }

    pub(super) fn row_height_tracker(
        &self,
        session_id: String,
        entry_idx: usize,
        first_viewport_idx: usize,
        viewport_center_idx: usize,
        cx: &Context<Self>,
    ) -> AnyElement {
        let metrics = self.transcript.layout_metrics.clone();
        let auto_follow = self.transcript.auto_follow_enabled;
        let pointer_down = self.transcript.user_pointer_down;
        let anim_in_flight = self.transcript.scroll_anim_in_flight;
        let weak = cx.weak_entity();
        canvas(
            move |bounds, window, cx| {
                let h: f32 = bounds.size.height.into();
                if !h.is_finite() || h <= 0.0 {
                    return;
                }
                let schedule_flush = {
                    let mut m = metrics.borrow_mut();
                    if m.session_id != session_id {
                        false
                    } else {
                        let rec = m.height_index.record_measured_height(
                            entry_idx,
                            h,
                            viewport_center_idx,
                        );
                        let delta = scroll_anchor_delta_for_measurement(
                            entry_idx,
                            first_viewport_idx,
                            rec,
                            auto_follow,
                            pointer_down,
                            anim_in_flight,
                        );
                        // If a mounted row measures shorter than estimated (or shrinks via fold/collapse)
                        // while spacers are present, re-plan once so uncovered spacer gaps fill promptly.
                        let shrank_with_spacers = rec.delta_px < -HEIGHT_CHANGE_EPS_PX
                            && m.last_plan.as_ref().is_some_and(|p| {
                                p.top_spacer_px.is_some() || p.bottom_spacer_px.is_some()
                            });
                        if delta.abs() > HEIGHT_CHANGE_EPS_PX || shrank_with_spacers {
                            m.pending_anchor_delta += delta;
                            m.pending_replan |= shrank_with_spacers;
                            if !m.anchor_flush_scheduled {
                                m.anchor_flush_scheduled = true;
                                true
                            } else {
                                false
                            }
                        } else {
                            false
                        }
                    }
                };
                if schedule_flush {
                    let metrics_flush = metrics.clone();
                    let sid_flush = session_id.clone();
                    let weak = weak.clone();
                    window.defer(cx, move |_, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            let (delta, replan) = {
                                let mut m = metrics_flush.borrow_mut();
                                m.anchor_flush_scheduled = false;
                                if m.session_id == sid_flush {
                                    let d = std::mem::take(&mut m.pending_anchor_delta);
                                    let r = std::mem::take(&mut m.pending_replan);
                                    (d, r)
                                } else {
                                    m.pending_anchor_delta = 0.0;
                                    m.pending_replan = false;
                                    (0.0, false)
                                }
                            };
                            if this.active_session().id == sid_flush && !this.review.is_open() {
                                let mut notify = replan;
                                if delta.abs() > HEIGHT_CHANGE_EPS_PX
                                    && !this.transcript.auto_follow_enabled
                                    && !this.transcript.user_pointer_down
                                    && !this.transcript.scroll_anim_in_flight
                                {
                                    let cur_y: f32 = this.flight_scroll_handle.offset().y.into();
                                    let next_y = (cur_y - delta).min(0.0);
                                    this.flight_scroll_handle
                                        .set_offset(point(px(0.), px(next_y)));
                                    notify = true;
                                }
                                if notify {
                                    cx.notify();
                                }
                            }
                        });
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
        .size_full()
        .into_any_element()
    }

    pub(super) fn render_turn_fold_button(
        &self,
        idx: usize,
        p: &OledPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id(ElementId::Name(SharedString::from(format!(
                "fold-turn-{idx}"
            ))))
            .px(px(6.))
            .py(px(2.))
            .rounded(crate::ui::palette::corner(5.))
            .flex()
            .items_center()
            .gap_1()
            .cursor_pointer()
            .text_size(crate::ui::theme::ts(11.))
            .text_color(p.ink_3)
            .hover(|s| s.bg(p.hover).text_color(p.ink_1))
            .active(|s| crate::ui::theme::press(s, 0.76))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.toggle_turn_fold_at(idx, cx);
                }),
            )
            .child(
                svg()
                    .path("icons/chevron-down.svg")
                    .size(px(10.5))
                    .text_color(p.ink_3),
            )
            .child("Fold")
            .into_any_element()
    }

    pub(super) fn render_folded_turn_row(
        &self,
        sid: &str,
        idx: usize,
        entry: &FlightEntry,
        p: &OledPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(summary) = summarize_turn_for_fold(entry) else {
            return div().into_any_element();
        };
        let provider_opt = match entry {
            FlightEntry::AgentTurn { model, .. } if self.config.appearance.show_provider_logos => {
                Some(model.provider)
            }
            _ => None,
        };
        let meta_label = match entry {
            FlightEntry::Prompt { timestamp, .. } => Some(timestamp.format("%H:%M").to_string()),
            FlightEntry::AgentTurn { duration_label, .. } if !duration_label.is_empty() => {
                Some(duration_label.clone())
            }
            _ => None,
        };
        let tool_badge = format_tool_call_count(summary.tool_count);

        div()
            .id(ElementId::Name(SharedString::from(format!(
                "folded-turn-{sid}-{idx}"
            ))))
            .relative()
            .w_full()
            .rounded(crate::ui::palette::corner(7.))
            .bg(p.bg_1)
            .border_1()
            .border_color(p.line)
            .px_2p5()
            .py_1p5()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .cursor_pointer()
            .hover(|s| s.bg(p.hover))
            .active(|s| crate::ui::theme::press(s, 0.82))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    window.prevent_default();
                    this.toggle_turn_fold_at(idx, cx);
                }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        svg()
                            .path("icons/chevron-right.svg")
                            .size(px(12.))
                            .flex_shrink_0()
                            .text_color(p.ink_3),
                    )
                    .when_some(provider_opt, |d, provider| {
                        d.child(self.render_provider_icon(provider, 11.5))
                    })
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(crate::ui::theme::ts(11.5))
                            .font_medium()
                            .text_color(p.ink_1)
                            .child(summary.role),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(crate::ui::theme::ts(11.5))
                            .text_color(p.ink_3)
                            .child(summary.first_line),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .when_some(tool_badge, |d, tb| {
                        d.child(
                            div()
                                .px(px(5.5))
                                .py(px(1.))
                                .rounded(crate::ui::palette::corner(4.))
                                .bg(p.bg_2)
                                .text_size(crate::ui::theme::ts(10.5))
                                .font_medium()
                                .text_color(p.ink_2)
                                .child(tb),
                        )
                    })
                    .when_some(meta_label, |d, meta| {
                        d.child(
                            div()
                                .text_size(crate::ui::theme::ts(10.5))
                                .text_color(p.ink_3)
                                .child(meta),
                        )
                    })
                    .child(
                        div()
                            .text_size(crate::ui::theme::ts(11.))
                            .font_medium()
                            .text_color(p.ink_2)
                            .child("Expand"),
                    ),
            )
            .into_any_element()
    }

    fn active_approval_matches(&self, expected_sid: &str, expected_req_id: &str) -> bool {
        let sess = self.active_session();
        sess.id == expected_sid
            && sess
                .pending_approval
                .as_ref()
                .is_some_and(|req| req.id == expected_req_id)
    }

    /// Renders the inline permission approval card inside the transcript (at the end of the
    /// requesting turn, or at the end of the transcript if no matching tool call exists).
    /// Every choice routes strictly through `MuApp::resolve_approval` after verifying the active
    /// session and request id match, so double clicks, remote resolution, or session switching can
    /// never double-send or resolve a different request.
    pub(super) fn render_inline_approval_card(
        &self,
        session_id: &str,
        req: &ApprovalRequest,
        p: &OledPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let armed = self.ensure_approval_arm_state(session_id, &req.id, cx);
        let code_font = self.appearance().code_font.clone();
        let title = if req.title.trim().is_empty() {
            "Approve command".to_string()
        } else {
            req.title.clone()
        };
        let (badge_bg, badge_fg) = approval_pending_badge_colors(p, req.dangerous);
        let badge_label = if req.dangerous {
            "Dangerous · Awaiting decision"
        } else {
            "Awaiting decision"
        };

        let sid_deny_down = session_id.to_string();
        let req_id_deny_down = req.id.clone();
        let sid_deny_up = session_id.to_string();
        let req_id_deny_up = req.id.clone();
        let sid_approve_down = session_id.to_string();
        let req_id_approve_down = req.id.clone();
        let sid_approve_up = session_id.to_string();
        let req_id_approve_up = req.id.clone();
        let sid_bypass_down = session_id.to_string();
        let req_id_bypass_down = req.id.clone();
        let sid_bypass_up = session_id.to_string();
        let req_id_bypass_up = req.id.clone();

        let track_sid = session_id.to_string();
        let track_req_id = req.id.clone();
        let metrics = self.transcript.layout_metrics.clone();
        let scroll_handle = self.flight_scroll_handle.clone();

        let btn_track_sid = session_id.to_string();
        let btn_track_req_id = req.id.clone();
        let btn_metrics = self.transcript.layout_metrics.clone();
        let btn_arm_tracker = self.transcript.approval_arm.clone();
        let btn_scroll_handle = self.flight_scroll_handle.clone();
        let btn_weak = cx.weak_entity();

        div()
            .id(ElementId::Name(SharedString::from(format!(
                "inline-approval-card-{session_id}-{}",
                req.id
            ))))
            .relative()
            .w_full()
            .min_w_0()
            .rounded(crate::ui::palette::corner(10.))
            .bg(p.bg_1)
            .border_1()
            .border_color(if req.dangerous { p.diff_del_fg } else { p.signal })
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                canvas(
                    move |bounds, _window, _cx| {
                        let vp_top: f32 = scroll_handle.bounds().origin.y.into();
                        let scroll_y: f32 = scroll_handle.offset().y.into();
                        let card_top: f32 = bounds.origin.y.into();
                        let card_bottom: f32 = bounds.bottom().into();
                        let content_top = (card_top - vp_top) - scroll_y;
                        let content_bottom = (card_bottom - vp_top) - scroll_y;

                        let mut m = metrics.borrow_mut();
                        if m.session_id == track_sid {
                            let existing_buttons = m
                                .approval_card
                                .as_ref()
                                .filter(|c| c.request_id == track_req_id)
                                .and_then(|c| c.buttons_bounds);
                            m.approval_card = Some(MeasuredApprovalCard {
                                request_id: track_req_id.clone(),
                                content_top,
                                content_bottom,
                                buttons_bounds: existing_buttons,
                            });
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0()
                .size_full(),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                svg()
                                    .path("icons/terminal.svg")
                                    .size(px(13.5))
                                    .flex_shrink_0()
                                    .text_color(if req.dangerous {
                                        p.diff_del_fg
                                    } else {
                                        p.ink_1
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(crate::ui::theme::ts(12.5))
                                    .font_semibold()
                                    .text_color(p.ink_1)
                                    .child(title),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .px(px(6.5))
                            .py(px(1.5))
                            .rounded(crate::ui::palette::corner(4.))
                            .bg(badge_bg)
                            .text_size(crate::ui::theme::ts(10.5))
                            .font_medium()
                            .text_color(badge_fg)
                            .child(badge_label),
                    ),
            )
            .when(!req.command.trim().is_empty(), |d| {
                let cmd_layout = approval_command_box_layout(&req.command);
                let cmd_lines: Vec<String> = split_approval_command_lines(&req.command)
                    .into_iter()
                    .map(|line| {
                        if line.is_empty() {
                            " ".to_string()
                        } else {
                            line.to_string()
                        }
                    })
                    .collect();
                let cmd_scroll_key = format!("{session_id}:{}", req.id);
                let cmd_scroll_handle = self.transcript.approval_cmd_scroll_handle(&cmd_scroll_key);
                let cmd_scroll_for_wheel = cmd_scroll_handle.clone();
                let inner_max_h = (APPROVAL_CMD_MAX_HEIGHT_PX - 2.0).max(1.0);

                d.child(
                    div()
                        .relative()
                        .w_full()
                        .min_w_0()
                        .max_h(px(APPROVAL_CMD_MAX_HEIGHT_PX))
                        .when(cmd_layout.scrolls_vertically, |box_d| {
                            box_d.h(px(APPROVAL_CMD_MAX_HEIGHT_PX))
                        })
                        .rounded(crate::ui::palette::corner(6.))
                        .bg(p.bg_2)
                        .border_1()
                        .border_color(p.line)
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .id(ElementId::Name(SharedString::from(format!(
                                    "inline-approval-cmd-{session_id}-{}",
                                    req.id
                                ))))
                                .w_full()
                                .min_w_0()
                                .min_h_0()
                                .max_h(px(inner_max_h))
                                .when(cmd_layout.scrolls_vertically, |vp| {
                                    vp.flex_1().overflow_scroll()
                                })
                                .when(!cmd_layout.scrolls_vertically, |vp| {
                                    vp.overflow_x_scroll().restrict_scroll_to_axis()
                                })
                                .flex()
                                .flex_col()
                                .items_start()
                                .track_scroll(&cmd_scroll_handle)
                                .on_scroll(move |ev: &ScrollEvent, window, cx| {
                                    let delta = ev.delta.pixel_delta(window.line_height());
                                    let max_off = cmd_scroll_for_wheel.max_offset();
                                    let off = cmd_scroll_for_wheel.offset();
                                    // Offsets run from 0 down to -max; a positive delta moves back toward 0.
                                    // At a limit the wheel passes through so the transcript can still scroll.
                                    let room = |d: Pixels, o: Pixels, max: Pixels| {
                                        (d > px(0.01) && o < px(-0.5))
                                            || (d < px(-0.01) && o > -max + px(0.5))
                                    };
                                    let absorbs_y = room(delta.y, off.y, max_off.y);
                                    let absorbs_x = room(delta.x, off.x, max_off.x);
                                    if absorbs_y || absorbs_x {
                                        cx.stop_propagation();
                                    }
                                })
                                .child(
                                    div()
                                        .flex_none()
                                        .min_w_full()
                                        .px_2p5()
                                        .py_2()
                                        .flex()
                                        .flex_col()
                                        .items_start()
                                        .font_family(code_font)
                                        .text_size(crate::ui::theme::ts(12.))
                                        .line_height(px(APPROVAL_CMD_LINE_HEIGHT_PX))
                                        .text_left()
                                        .text_color(p.ink_1)
                                        .children(cmd_lines.into_iter().map(|line| {
                                            div()
                                                .flex_shrink_0()
                                                .whitespace_nowrap()
                                                .text_left()
                                                .child(line)
                                        })),
                                ),
                        )
                        .when(cmd_layout.scrolls_vertically, |box_d| {
                            box_d.vertical_scrollbar(&cmd_scroll_handle)
                        })
                        .horizontal_scrollbar(&cmd_scroll_handle),
                )
            })
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .relative()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap_1p5()
                            .child(
                                canvas(
                                    move |bounds, window, cx| {
                                        let vp_bounds = btn_scroll_handle.bounds();
                                        let vp_top: f32 = vp_bounds.origin.y.into();
                                        let vp_h: f32 = vp_bounds.size.height.into();
                                        let scroll_y: f32 = btn_scroll_handle.offset().y.into();
                                        let btn_top: f32 = bounds.origin.y.into();
                                        let btn_bottom: f32 = bounds.bottom().into();
                                        let buttons_top = (btn_top - vp_top) - scroll_y;
                                        let buttons_bottom = (btn_bottom - vp_top) - scroll_y;
                                        let current_rect = WindowRect {
                                            x: bounds.origin.x.into(),
                                            y: btn_top,
                                            width: bounds.size.width.into(),
                                            height: bounds.size.height.into(),
                                        };

                                        let mut should_notify = false;
                                        {
                                            let mut m = btn_metrics.borrow_mut();
                                            if m.session_id == btn_track_sid {
                                                match m.approval_card.as_mut() {
                                                    Some(card)
                                                        if card.request_id == btn_track_req_id =>
                                                    {
                                                        card.buttons_bounds =
                                                            Some((buttons_top, buttons_bottom));
                                                    }
                                                    _ => {
                                                        m.approval_card =
                                                            Some(MeasuredApprovalCard {
                                                                request_id: btn_track_req_id
                                                                    .clone(),
                                                                content_top: buttons_top,
                                                                content_bottom: buttons_bottom,
                                                                buttons_bounds: Some((
                                                                    buttons_top,
                                                                    buttons_bottom,
                                                                )),
                                                            });
                                                    }
                                                }
                                                let actual_sticky =
                                                    should_show_approval_sticky_notice(
                                                        true,
                                                        Some((buttons_top, buttons_bottom)),
                                                        scroll_y,
                                                        vp_h,
                                                    );
                                                if actual_sticky != m.last_rendered_sticky_notice {
                                                    m.last_rendered_sticky_notice = actual_sticky;
                                                    should_notify = true;
                                                }
                                            }
                                        }

                                        let rearm_now = {
                                            let mut arm = btn_arm_tracker.borrow_mut();
                                            let key = (
                                                btn_track_sid.clone(),
                                                btn_track_req_id.clone(),
                                            );
                                            let prev_rect = arm
                                                .last_window_bounds
                                                .as_ref()
                                                .filter(|(k, _)| *k == key)
                                                .map(|(_, rect)| *rect);
                                            arm.last_window_bounds =
                                                Some((key.clone(), current_rect));
                                            if approval_bounds_changed(prev_rect, current_rect) {
                                                let now = Instant::now();
                                                let prev_since = arm.armed_from.get(&key).copied();
                                                let was_armed = is_approval_armed(prev_since, now);
                                                let had_press = arm.pressed_button.take().is_some()
                                                    || arm.pressed_key.take().is_some();
                                                arm.armed_from.insert(key, now);
                                                arm.scheduled_for = None;
                                                if was_armed || had_press {
                                                    should_notify = true;
                                                }
                                                Some(now)
                                            } else {
                                                None
                                            }
                                        };

                                        if should_notify || rearm_now.is_some() {
                                            let weak = btn_weak.clone();
                                            let sid = btn_track_sid.clone();
                                            let req_id = btn_track_req_id.clone();
                                            window.defer(cx, move |_, cx| {
                                                let _ = weak.update(cx, |this, cx| {
                                                    if let Some(now) = rearm_now
                                                        && this.active_approval_matches(
                                                            &sid, &req_id,
                                                        )
                                                    {
                                                        let current_ts = this
                                                            .transcript
                                                            .approval_arm
                                                            .borrow()
                                                            .armed_from
                                                            .get(&(sid.clone(), req_id.clone()))
                                                            .copied();
                                                        if current_ts == Some(now) {
                                                            this.schedule_approval_arm_wakeup(
                                                                &sid, &req_id, now, cx,
                                                            );
                                                        }
                                                    }
                                                    if should_notify {
                                                        cx.notify();
                                                    }
                                                });
                                            });
                                        }
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .inset_0()
                                .size_full(),
                            )
                            .child({
                                let approval_interactive =
                                    approval_controls_interactive(self.has_modal_overlay_open());
                                let sid_deny_kd = sid_deny_down.clone();
                                let req_id_deny_kd = req_id_deny_down.clone();
                                let sid_deny_ku = sid_deny_up.clone();
                                let req_id_deny_ku = req_id_deny_up.clone();
                                approval_action_button(
                                    ElementId::Name(SharedString::from(format!(
                                        "deny-approval-{session_id}-{}",
                                        req.id
                                    ))),
                                    p,
                                    ButtonVariant::Secondary,
                                    "Deny",
                                    "Deny pending command",
                                    px(11.5),
                                    armed,
                                    approval_interactive,
                                )
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, window, cx| {
                                        window.prevent_default();
                                        cx.stop_propagation();
                                        this.on_approval_button_mouse_down(
                                            &sid_deny_down,
                                            &req_id_deny_down,
                                            ApprovalButton::Deny,
                                        );
                                    }),
                                )
                                .on_mouse_up(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, window, cx| {
                                        window.prevent_default();
                                        this.on_approval_button_mouse_up(
                                            &sid_deny_up,
                                            &req_id_deny_up,
                                            ApprovalButton::Deny,
                                            cx,
                                        );
                                    }),
                                )
                                .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                                    this.on_approval_button_key_down(
                                        ev,
                                        &sid_deny_kd,
                                        &req_id_deny_kd,
                                        ApprovalButton::Deny,
                                        window,
                                        cx,
                                    );
                                }))
                                .on_key_up(cx.listener(move |this, ev: &KeyUpEvent, window, cx| {
                                    this.on_approval_button_key_up(
                                        ev,
                                        &sid_deny_ku,
                                        &req_id_deny_ku,
                                        ApprovalButton::Deny,
                                        window,
                                        cx,
                                    );
                                }))
                            })
                            .child({
                                let approval_interactive =
                                    approval_controls_interactive(self.has_modal_overlay_open());
                                let sid_approve_kd = sid_approve_down.clone();
                                let req_id_approve_kd = req_id_approve_down.clone();
                                let sid_approve_ku = sid_approve_up.clone();
                                let req_id_approve_ku = req_id_approve_up.clone();
                                approval_action_button(
                                    ElementId::Name(SharedString::from(format!(
                                        "accept-approval-{session_id}-{}",
                                        req.id
                                    ))),
                                    p,
                                    ButtonVariant::Primary,
                                    "Approve",
                                    "Approve pending command",
                                    px(11.5),
                                    armed,
                                    approval_interactive,
                                )
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, window, cx| {
                                        window.prevent_default();
                                        cx.stop_propagation();
                                        this.on_approval_button_mouse_down(
                                            &sid_approve_down,
                                            &req_id_approve_down,
                                            ApprovalButton::Approve,
                                        );
                                    }),
                                )
                                .on_mouse_up(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, window, cx| {
                                        window.prevent_default();
                                        this.on_approval_button_mouse_up(
                                            &sid_approve_up,
                                            &req_id_approve_up,
                                            ApprovalButton::Approve,
                                            cx,
                                        );
                                    }),
                                )
                                .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                                    this.on_approval_button_key_down(
                                        ev,
                                        &sid_approve_kd,
                                        &req_id_approve_kd,
                                        ApprovalButton::Approve,
                                        window,
                                        cx,
                                    );
                                }))
                                .on_key_up(cx.listener(move |this, ev: &KeyUpEvent, window, cx| {
                                    this.on_approval_button_key_up(
                                        ev,
                                        &sid_approve_ku,
                                        &req_id_approve_ku,
                                        ApprovalButton::Approve,
                                        window,
                                        cx,
                                    );
                                }))
                            })
                            .child({
                                let approval_interactive =
                                    approval_controls_interactive(self.has_modal_overlay_open());
                                let sid_bypass_kd = sid_bypass_down.clone();
                                let req_id_bypass_kd = req_id_bypass_down.clone();
                                let sid_bypass_ku = sid_bypass_up.clone();
                                let req_id_bypass_ku = req_id_bypass_up.clone();
                                approval_action_button(
                                    ElementId::Name(SharedString::from(format!(
                                        "accept-bypass-approval-{session_id}-{}",
                                        req.id
                                    ))),
                                    p,
                                    ButtonVariant::AccentSoft,
                                    "Approve & Bypass",
                                    "Approve pending command and enable bypass permissions",
                                    px(11.),
                                    armed,
                                    approval_interactive,
                                )
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, window, cx| {
                                        window.prevent_default();
                                        cx.stop_propagation();
                                        this.on_approval_button_mouse_down(
                                            &sid_bypass_down,
                                            &req_id_bypass_down,
                                            ApprovalButton::ApproveAndBypass,
                                        );
                                    }),
                                )
                                .on_mouse_up(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, window, cx| {
                                        window.prevent_default();
                                        this.on_approval_button_mouse_up(
                                            &sid_bypass_up,
                                            &req_id_bypass_up,
                                            ApprovalButton::ApproveAndBypass,
                                            cx,
                                        );
                                    }),
                                )
                                .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                                    this.on_approval_button_key_down(
                                        ev,
                                        &sid_bypass_kd,
                                        &req_id_bypass_kd,
                                        ApprovalButton::ApproveAndBypass,
                                        window,
                                        cx,
                                    );
                                }))
                                .on_key_up(cx.listener(move |this, ev: &KeyUpEvent, window, cx| {
                                    this.on_approval_button_key_up(
                                        ev,
                                        &sid_bypass_ku,
                                        &req_id_bypass_ku,
                                        ApprovalButton::ApproveAndBypass,
                                        window,
                                        cx,
                                    );
                                }))
                            }),
                    )
                    .child(
                        div()
                            .text_size(crate::ui::theme::ts(11.))
                            .text_color(p.ink_3)
                            .child("Paused until you choose"),
                    ),
            )
            .into_any_element()
    }

    fn measured_pending_approval_buttons(
        &self,
        session_id: &str,
        req_id: &str,
    ) -> Option<(f32, f32)> {
        let m = self.transcript.layout_metrics.borrow();
        if m.session_id == session_id {
            m.approval_card
                .as_ref()
                .filter(|c| c.request_id == req_id)
                .and_then(|c| c.buttons_bounds)
        } else {
            None
        }
    }

    /// Compact sticky notice above the composer when a pending approval card is scrolled out of
    /// view. Pointer only ("Approval needed" + "Show"), never a second set of approve buttons.
    pub(super) fn render_approval_sticky_notice(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let _area = crate::ui::theme::enter(crate::ui::theme::tokens::Area::Questions);
        // The Research view shows the card itself.
        if self.research_is_open() {
            return None;
        }
        let sess = self.active_session();
        let req = sess.pending_approval.as_ref()?;
        let offset_y: f32 = self.flight_scroll_handle.offset().y.into();
        let vp_h: f32 = self.flight_scroll_handle.bounds().size.height.into();
        let measured_buttons = self.measured_pending_approval_buttons(&sess.id, &req.id);

        let show = should_show_approval_sticky_notice(true, measured_buttons, offset_y, vp_h);
        {
            let mut m = self.transcript.layout_metrics.borrow_mut();
            if m.session_id == sess.id {
                m.last_rendered_sticky_notice = show;
            }
        }
        if !show {
            return None;
        }

        let p = self.palette();
        let accent_ink = transcript_accent_ink(&p);
        let preview = if !req.command.trim().is_empty() {
            // First line only: a multi-line command would grow the notice over the whole transcript.
            let cmd = req.command.trim();
            let first = cmd.lines().next().unwrap_or("");
            if first.len() < cmd.len() { format!("{first} …") } else { first.to_string() }
        } else {
            req.title.trim().to_string()
        };

        Some(
            div()
                .id("approval-sticky-notice")
                .w_full()
                .mb_2()
                .px_3()
                .py_1p5()
                .rounded(crate::ui::palette::corner(10.))
                .bg(p.signal_soft)
                .border_1()
                .border_color(p.signal)
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_shrink_0()
                                .w(px(6.))
                                .h(px(6.))
                                .rounded_full()
                                .bg(p.signal),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(crate::ui::theme::ts(11.5))
                                .font_semibold()
                                .text_color(accent_ink)
                                .child("Approval needed"),
                        )
                        .when(!preview.is_empty(), |d| {
                            d.child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(crate::ui::theme::ts(11.5))
                                    .text_color(p.ink_1)
                                    .child(preview),
                            )
                        }),
                )
                .child(
                    a11y_button(
                        chrome_pill("approval-sticky-show-btn", &p, false, crate::ui::palette::corner(5.)),
                        p.signal,
                        "Show pending approval",
                        approval_controls_interactive(self.has_modal_overlay_open()),
                    )
                        .flex_shrink_0()
                        .h(px(24.))
                        .px(px(8.))
                        .bg(p.bg_0)
                        .border_1()
                        .border_color(p.signal)
                        .on_click(cx.listener(|this, _, window, cx| {
                            if !approval_controls_interactive(this.has_modal_overlay_open()) {
                                return;
                            }
                            window.prevent_default();
                            cx.stop_propagation();
                            this.scroll_transcript_to_decision(cx);
                        }))
                        .child(
                            div()
                                .text_size(crate::ui::theme::ts(11.))
                                .font_medium()
                                .text_color(p.ink_1)
                                .child("Show"),
                        ),
                )
                .into_any_element(),
        )
    }

    /// Scroll offset (`<= 0`) that brings the prompt at `idx` to the top of the viewport.
    fn prompt_scroll_y(&self, idx: usize) -> Option<f32> {
        let sess = self.active_session();
        let mut m = self.transcript.layout_metrics.borrow_mut();
        if m.session_id != sess.id {
            return None;
        }
        let (ws, header) = m
            .last_plan
            .as_ref()
            .map(|plan| (plan.window_start, plan.header_offset_px))?;
        if idx < ws || idx >= sess.entries.len() {
            return None;
        }
        let max_y: f32 = self.flight_scroll_handle.max_offset().y.into();
        let top = header + m.height_index.row_top_f64(ws, idx) as f32;
        let landing = if idx == ws && top <= NAV_TOP_PADDING_PX + 12.0 {
            0.0
        } else {
            top - NAV_TOP_PADDING_PX
        };
        top.is_finite().then(|| -landing.clamp(0.0, max_y.max(0.0)))
    }

    pub(super) fn scroll_transcript_to_prompt(&mut self, idx: usize, cx: &mut Context<Self>) {
        let Some(target_y) = self.prompt_scroll_y(idx) else {
            return;
        };
        self.transcript.user_pointer_down = false;
        self.transcript.auto_follow_enabled = false;
        self.transcript.pending_auto_follow = false;
        self.pending_scroll_bottom = false;
        self.animate_transcript_scroll_to(target_y, false, cx);
    }

    /// Index of the prompt whose exchange is at the top of the viewport.
    fn current_prompt_idx(&self) -> Option<usize> {
        let sess = self.active_session();
        let mut m = self.transcript.layout_metrics.borrow_mut();
        if m.session_id != sess.id {
            return None;
        }
        let (ws, header) = m
            .last_plan
            .as_ref()
            .map(|plan| (plan.window_start, plan.header_offset_px))?;
        let offset_y: f32 = self.flight_scroll_handle.offset().y.into();
        let max_y: f32 = self.flight_scroll_handle.max_offset().y.into();
        // Scrolled to the end: the newest exchange is the one being read.
        if is_near_bottom(offset_y, max_y, AUTO_FOLLOW_THRESHOLD_PX) {
            return find_earlier_prompt_index(&sess.entries, ws, sess.entries.len().saturating_sub(1));
        }
        let y = (-offset_y + NAV_TOP_PADDING_PX + 1.0 - header).max(0.0) as f64;
        let cursor = m.height_index.entry_at_y(ws, sess.entries.len(), y);
        find_earlier_prompt_index(&sess.entries, ws, cursor)
            .or_else(|| find_later_prompt_index(&sess.entries, ws))
    }

    /// Left-edge rail with one tick per message the user sent: the exchange being read is
    /// highlighted, hovering a tick previews it, and clicking jumps to it.
    /// Near the side bar, with one tick per message the user sent. The tick for the
    /// exchange in view is highlighted; the pointer magnifies the ticks around it like a lens,
    /// hovering previews the message, and clicking jumps to it. Left out when the message column
    /// leaves no room for it.
    pub(super) fn render_message_rail(
        &self,
        compact: bool,
        left_pad: f32,
        right_pad: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let _area = crate::ui::theme::enter(crate::ui::theme::tokens::Area::Chat);
        const PITCH: f32 = 10.0;
        const REST_W: f32 = 10.0;
        const ACTIVE_W: f32 = 14.0;
        const LENS_W: f32 = 30.0;
        const MAX_TICKS: usize = 60;
        if compact {
            return None;
        }
        let sess = self.active_session();
        let ws = {
            let m = self.transcript.layout_metrics.borrow();
            if m.session_id != sess.id {
                return None;
            }
            m.last_plan.as_ref()?.window_start
        };
        let max_y: f32 = self.flight_scroll_handle.max_offset().y.into();
        // Nothing to navigate when everything fits on screen.
        if max_y <= 1.0 {
            return None;
        }
        let shown: Vec<usize> = {
            let mut m = self.transcript.layout_metrics.borrow_mut();
            let entries_len = sess.entries.len();
            let need_rebuild = !matches!(
                &m.prompt_indices_cache,
                Some((cached_ws, cached_len, _)) if *cached_ws == ws && *cached_len == entries_len
            );
            if need_rebuild {
                let prompts: Vec<usize> = sess
                    .entries
                    .iter()
                    .enumerate()
                    .skip(ws)
                    .filter(|(_, e)| matches!(e, FlightEntry::Prompt { .. }))
                    .map(|(i, _)| i)
                    .collect();
                let tail = prompts[prompts.len().saturating_sub(MAX_TICKS)..].to_vec();
                m.prompt_indices_cache = Some((ws, entries_len, tail));
            }
            let cached = &m.prompt_indices_cache.as_ref().unwrap().2;
            if cached.len() < 2 {
                return None;
            }
            cached.clone()
        };
        let current = self.current_prompt_idx();
        let p = self.palette();
        let animate = !self.motion().is_reduced();

        // Like T3 Code: 40px from the side bar, in the gutter left of the message column (which
        // is centred like the composer, max 740px between the paddings). When the gutter is too
        // narrow for the ticks to clear the text, the rail moves closer, or is left out.
        let area = self.flight_scroll_handle.bounds();
        let area_w: f32 = area.size.width.into();
        let inner_w = (area_w - left_pad - right_pad).max(0.0);
        let text_left = left_pad + (inner_w - inner_w.min(740.0)) / 2.0;
        let rail_left = (text_left - REST_W - 14.0).min(40.0);
        if rail_left < 8.0 {
            return None;
        }
        let col_h = shown.len() as f32 * PITCH;
        let area_top: f32 = area.origin.y.into();
        let area_h: f32 = area.size.height.into();
        let col_top = area_top + (area_h - col_h) / 2.0;

        let rail = &self.transcript.rail;
        let hovered = rail.pointer_y.map(|y| {
            shown[((y / PITCH).floor().max(0.0) as usize).min(shown.len() - 1)]
        });
        // Lens width for the tick centred at `c` with the pointer at `y`.
        let lens = |y: Option<f32>, c: f32| -> f32 {
            y.map_or(0.0, |y| {
                let f = (1.0 - (y - c).abs() / (PITCH * 3.0)).max(0.0);
                REST_W + (LENS_W - REST_W) * f * f
            })
        };

        let mut column = div()
            .id("message-rail")
            .relative()
            .flex()
            .flex_col()
            .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                let y: f32 = f32::from(ev.position.y) - col_top;
                this.transcript.rail.pointer_y = Some(y.clamp(0.0, col_h - 0.01));
                cx.notify();
            }))
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                let rail = &mut this.transcript.rail;
                rail.epoch = rail.epoch.wrapping_add(1);
                if *over {
                    rail.leaving_from = None;
                } else {
                    rail.leaving_from = rail.pointer_y.take();
                }
                cx.notify();
            }));
        for (row, &idx) in shown.iter().enumerate() {
            let c = row as f32 * PITCH + PITCH / 2.0;
            let rest = if current == Some(idx) { ACTIVE_W } else { REST_W };
            let target = lens(rail.pointer_y, c).max(rest);
            let color = if hovered == Some(idx) || current == Some(idx) {
                p.ink_1
            } else if target > REST_W + 6.0 {
                p.ink_2
            } else {
                p.ink_3
            };
            let bar = div().h(px(2.)).rounded(px(1.)).bg(color);
            let bar = if !animate {
                bar.w(px(target)).into_any_element()
            } else if rail.pointer_y.is_some() {
                // Grow in from rest when the pointer arrives; afterwards widths follow it.
                bar.with_animation(
                    ElementId::Name(SharedString::from(format!("rail-in-{}-{idx}", rail.epoch))),
                    self.motion().animation(Duration::from_millis(180)).with_easing(crate::ui::motion::ease_out_ui()),
                    move |el, d| el.w(px(rest + (target - rest) * d)),
                )
                .into_any_element()
            } else if let Some(from_y) = rail.leaving_from {
                // Settle back to rest when it leaves.
                let from = lens(Some(from_y), c).max(rest);
                bar.with_animation(
                    ElementId::Name(SharedString::from(format!("rail-out-{}-{idx}", rail.epoch))),
                    self.motion().animation(Duration::from_millis(220)).with_easing(crate::ui::motion::ease_out_ui()),
                    move |el, d| el.w(px(from + (rest - from) * d)),
                )
                .into_any_element()
            } else {
                bar.w(px(rest)).into_any_element()
            };
            column = column.child(
                div()
                    .id(("message-rail-tick", idx))
                    .w(px(LENS_W + 4.))
                    .h(px(PITCH))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.scroll_transcript_to_prompt(idx, cx);
                    }))
                    .child(bar),
            );
        }
        if let Some(h) = hovered {
            let row = shown.iter().position(|&i| i == h).unwrap_or(0);
            let (title, reply) = rail_preview(&sess.entries, h);
            column = column.child(
                div()
                    .absolute()
                    .left(px(LENS_W + 10.))
                    .top(px(row as f32 * PITCH - 12.))
                    .w(px(300.))
                    .px(px(12.))
                    .py(px(10.))
                    .rounded(crate::ui::palette::corner(9.))
                    .bg(p.bg_2)
                    .border_1()
                    .border_color(p.line_strong)
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(cover())
                    .child(
                        div()
                            .text_size(crate::ui::theme::ts(12.5))
                            .font_medium()
                            .text_color(p.ink_1)
                            .child(title),
                    )
                    .when(!reply.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(crate::ui::theme::ts(12.))
                                .line_height(px(17.))
                                .text_color(p.ink_2)
                                .child(reply),
                        )
                    }),
            );
        }
        Some(
            div()
                .absolute()
                .left(px(rail_left))
                .top_0()
                .bottom_0()
                .flex()
                .items_center()
                .child(column)
                .into_any_element(),
        )
    }

    /// Bottom controls floating over the transcript, centred on the composer: the Decision jump
    /// while an approval card is out of view, and a round "latest" button whenever the view is
    /// away from the end. The button shows an arrow, or bouncing dots while the agent works.
    pub(super) fn render_transcript_jump_controls(
        &self,
        left_pad: f32,
        right_pad: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let _area = crate::ui::theme::enter(crate::ui::theme::tokens::Area::Chat);
        let sess = self.active_session();
        let offset_y: f32 = self.flight_scroll_handle.offset().y.into();
        let max_y: f32 = self.flight_scroll_handle.max_offset().y.into();
        let vp_h: f32 = self.flight_scroll_handle.bounds().size.height.into();
        let measured_buttons = sess
            .pending_approval
            .as_ref()
            .and_then(|req| self.measured_pending_approval_buttons(&sess.id, &req.id));
        let show_decision =
            show_decision_nav_button(sess.pending_approval.is_some(), measured_buttons, offset_y, vp_h);
        let show_latest = show_latest_nav_button(!sess.entries.is_empty(), offset_y, max_y);
        if !show_decision && !show_latest {
            return None;
        }

        let p = self.palette();
        let accent_ink = transcript_accent_ink(&p);
        let hover_bg = p.hover;
        let interactive = !self.has_modal_overlay_open();
        let working = self.is_running();
        let bounce = working && self.motion().allow_ambient_pulse();

        let mut row = div().relative().flex().items_center().gap_2().child(cover());
        if show_decision {
            row = row.child(
                div()
                    .id("jump-to-decision-btn")
                    .h(px(28.))
                    .px(px(10.))
                    .rounded(px(14.))
                    .bg(p.bg_2)
                    .border_1()
                    .border_color(p.signal)
                    .shadow_lg()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover_bg))
                    .active(|s| crate::ui::theme::press(s, 0.78))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.scroll_transcript_to_decision(cx);
                        }),
                    )
                    .child(div().w(px(5.5)).h(px(5.5)).rounded_full().bg(p.signal))
                    .child(
                        div()
                            .text_size(crate::ui::theme::ts(11.))
                            .font_medium()
                            .text_color(accent_ink)
                            .child("Decision"),
                    ),
            );
        }
        if show_latest {
            let glyph = if working {
                let mut dots = div().flex().items_center().gap(px(3.));
                for i in 0..3 {
                    let dot = div().w(px(5.)).h(px(5.)).rounded_full().bg(p.signal);
                    dots = dots.child(if bounce {
                        // The dots stay put; a smooth fade passes through them, each a third
                        // of a cycle after the one before.
                        scene_pulse(
                            pulse_dot_glow(1200, (1.0 - i as f32 / 3.0) % 1.0, 0.25, 1.0),
                            dot,
                        )
                    } else {
                        dot.into_any_element()
                    });
                }
                dots.into_any_element()
            } else {
                svg()
                    .path("icons/arrow-down.svg")
                    .size(px(15.))
                    .text_color(p.ink_1)
                    .into_any_element()
            };
            row = row.child(
                a11y_button(div().id("jump-to-latest-btn"), p.signal, "Jump to latest message", interactive)
                    .w(px(30.))
                    .h(px(30.))
                    .rounded_full()
                    .bg(p.bg_2)
                    .border_1()
                    .border_color(p.line_strong)
                    .shadow_lg()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover_bg))
                    .active(|s| crate::ui::theme::press(s, 0.78))
                    .tooltip(move |window, cx| {
                        Tooltip::new(if working {
                            "Still working · jump to latest"
                        } else {
                            "Jump to latest message"
                        })
                        .build(window, cx)
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.scroll_transcript_to_latest(cx);
                        }),
                    )
                    .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                        if !ev.is_keyboard() || this.has_modal_overlay_open() {
                            return;
                        }
                        this.scroll_transcript_to_latest(cx);
                    }))
                    .child(glyph),
            );
        }
        Some(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom(px(10.))
                // The composer's own side paddings, so the controls centre on it.
                .pl(px(left_pad))
                .pr(px(right_pad))
                .flex()
                .justify_center()
                .child(row)
                .into_any_element(),
        )
    }
}

/// Opacity of a working dot at cycle position `t` (0..1): a smooth rise to full and back to
/// 0.3, so the three staggered dots read as a wave of light.
fn dot_glow(t: f32) -> f32 {
    0.3 + 0.7 * (0.5 - 0.5 * (t * std::f32::consts::TAU).cos())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_heights_come_back_with_their_session() {
        use crate::ui::transcript_nav::DEFAULT_ENTRY_HEIGHT_PX;
        let mut m = TranscriptLayoutMetrics::default();
        let visit = |m: &mut TranscriptLayoutMetrics, id: &str, rows: Option<usize>| {
            m.reset_for_session(id.into());
            let was = (m.height_index.height_of(3), m.restored, m.settled_rows);
            m.settled_rows = rows;
            was
        };
        visit(&mut m, "a", Some(9));
        m.height_index.record_measured_height(3, 700.0, 3);
        m.last_viewport_width = Some(800.0);
        assert_eq!(visit(&mut m, "b", None), (DEFAULT_ENTRY_HEIGHT_PX, false, None));
        m.height_index.record_measured_height(3, 500.0, 3);
        m.last_viewport_width = Some(600.0);
        assert_eq!(visit(&mut m, "a", Some(9)), (700.0, true, Some(9)));
        assert_eq!(m.last_viewport_width, Some(800.0));
        // "b" was still running when it was left, so its heights are measured again.
        assert_eq!(visit(&mut m, "b", None), (DEFAULT_ENTRY_HEIGHT_PX, false, None));
    }

    #[test]
    fn latest_dots_glow_in_turn() {
        assert!((dot_glow(0.0) - 0.3).abs() < 1e-5);
        assert!((dot_glow(0.5) - 1.0).abs() < 1e-5);
        assert!((dot_glow(1.0) - 0.3).abs() < 1e-4);
        // Staggered by a third, the brightest dot moves along: first, then second, then third.
        let at = |t: f32| (0..3).map(|i| dot_glow((t + 1.0 - i as f32 / 3.0) % 1.0)).collect::<Vec<_>>();
        let brightest = |v: Vec<f32>| (0..3).max_by(|&a, &b| v[a].total_cmp(&v[b])).unwrap();
        assert_eq!(brightest(at(0.5)), 0);
        assert_eq!(brightest(at(0.5 + 1.0 / 3.0)), 1);
        assert_eq!(brightest(at(0.5 + 2.0 / 3.0 - 1.0)), 2);
    }
    use crate::config::AppearanceSettings;
    use crate::ui::highlight::TokenKind;

    #[test]
    fn fold_key_is_scoped_by_session_entry_and_segment() {
        let k1 = code_block_key("sess-1", 2, 0);
        let k2 = code_block_key("sess-1", 2, 1);
        let k3 = code_block_key("sess-1", 3, 0);
        let k4 = code_block_key("sess-2", 2, 0);
        assert_eq!(k1, "code-sess-1-2-0");
        assert_ne!(k1, k2);
        assert_ne!(k1, k3);
        assert_ne!(k1, k4);
    }

    #[test]
    fn default_collapse_applies_only_to_long_finished_blocks() {
        assert!(!should_default_collapse(24, false));
        assert!(should_default_collapse(25, false));
        assert!(!should_default_collapse(40, true));
        assert!(!should_default_collapse(10, true));
    }

    #[test]
    fn streaming_block_stays_expanded_while_loaded_long_block_starts_collapsed() {
        let mut folded = HashSet::new();
        let streamed_key = code_block_key("s1", 0, 0);
        let loaded_key = code_block_key("s1", 0, 1);
        let short_key = code_block_key("s1", 0, 2);

        // Long block seen while streaming stays expanded after streaming finishes
        assert!(!resolve_code_block_folded(&mut folded, &streamed_key, 40, true));
        assert!(!resolve_code_block_folded(&mut folded, &streamed_key, 40, false));

        // Long block first seen after streaming finished (e.g. loaded from disk) starts collapsed
        assert!(resolve_code_block_folded(&mut folded, &loaded_key, 40, false));
        // User expands the loaded block -> stays expanded across re-renders
        toggle_code_block_folded(&mut folded, &loaded_key, true);
        assert!(!resolve_code_block_folded(&mut folded, &loaded_key, 40, false));

        // Independent short block is unaffected and starts expanded
        assert!(!resolve_code_block_folded(&mut folded, &short_key, 8, false));
        toggle_code_block_folded(&mut folded, &short_key, false);
        assert!(resolve_code_block_folded(&mut folded, &short_key, 8, false));
        // Loaded block still expanded
        assert!(!resolve_code_block_folded(&mut folded, &loaded_key, 40, false));

        // User manually collapses a streaming block -> stays collapsed after streaming ends
        let manual_stream_key = code_block_key("s1", 1, 0);
        assert!(!resolve_code_block_folded(&mut folded, &manual_stream_key, 30, true));
        toggle_code_block_folded(&mut folded, &manual_stream_key, false);
        assert!(resolve_code_block_folded(&mut folded, &manual_stream_key, 30, true));
        assert!(resolve_code_block_folded(&mut folded, &manual_stream_key, 30, false));
    }

    #[test]
    fn clear_code_block_state_removes_truncated_entries_only() {
        let mut folded = HashSet::from([
            "e:code-s1-1-0".to_string(),
            "f:code-s1-2-0".to_string(),
            "e:code-s1-4-1".to_string(),
            "f:code-s2-3-0".to_string(),
        ]);
        let mut copied = Some("code-s1-2-0".to_string());

        clear_code_block_state_from(&mut folded, &mut copied, "s1", 2);

        assert!(folded.contains("e:code-s1-1-0"));
        assert!(!folded.contains("f:code-s1-2-0"));
        assert!(!folded.contains("e:code-s1-4-1"));
        assert!(folded.contains("f:code-s2-3-0"));
        assert_eq!(copied, None);
    }

    #[test]
    fn merge_color_runs_combines_adjacent_same_color_spans() {
        let p = OledPalette::from_appearance(&AppearanceSettings::default());
        let spans = vec![
            CachedSpan {
                kind: TokenKind::Plain,
                range: 0..3,
            },
            CachedSpan {
                kind: TokenKind::Plain,
                range: 3..6,
            },
            CachedSpan {
                kind: TokenKind::Keyword,
                range: 6..9,
            },
            CachedSpan {
                kind: TokenKind::Macro,
                range: 9..13,
            },
            CachedSpan {
                kind: TokenKind::Attribute,
                range: 13..18,
            },
        ];
        let merged = merge_color_runs(&spans, &p);
        assert_eq!(merged.len(), 3);
        assert_eq!(merged[0].0, 0..6);
        assert_eq!(merged[1].0, 6..9);
        assert_eq!(merged[2].0, 9..18);
    }

    #[test]
    fn classify_diff_line_handles_headers_and_strips_prefix_for_gutter() {
        assert_eq!(
            classify_diff_line("+++ b/src/main.rs"),
            (InlineDiffKind::Header, "+++ b/src/main.rs")
        );
        assert_eq!(
            classify_diff_line("--- a/src/main.rs"),
            (InlineDiffKind::Header, "--- a/src/main.rs")
        );
        assert_eq!(
            classify_diff_line("@@ -1,3 +1,4 @@"),
            (InlineDiffKind::Header, "@@ -1,3 +1,4 @@")
        );
        assert_eq!(
            classify_diff_line("+let x = 1;"),
            (InlineDiffKind::Added, "let x = 1;")
        );
        assert_eq!(
            classify_diff_line("-let x = 0;"),
            (InlineDiffKind::Removed, "let x = 0;")
        );
        assert_eq!(
            classify_diff_line(" context"),
            (InlineDiffKind::Context, " context")
        );
    }

    #[test]
    fn approval_and_nav_colors_meet_aa_contrast_across_all_surfaces_and_accents() {
        use crate::config::SurfaceTheme;
        use crate::ui::palette::ACCENT_PRESETS;

        for theme in SurfaceTheme::all() {
            for (_, hex) in ACCENT_PRESETS {
                let app = AppearanceSettings {
                    theme,
                    accent_hex: hex.to_string(),
                    ..AppearanceSettings::default()
                };
                let p = OledPalette::from_appearance(&app);

                // Accent ink on signal_soft over bg_0 / bg_1 / bg_2 (Decision pill, Sticky notice, Approve & Bypass)
                let accent_ink = transcript_accent_ink(&p);
                for bg in [p.bg_0, p.bg_1, p.bg_2] {
                    let surface = blend_over(p.signal_soft, bg);
                    let ratio = wcag_contrast(accent_ink, surface);
                    assert!(
                        ratio >= 4.5,
                        "transcript_accent_ink on {theme:?} ({hex}) has contrast {ratio:.2} < 4.5"
                    );
                }

                // Pending & dangerous badges on card surface bg_1
                for dangerous in [false, true] {
                    let (badge_bg, badge_fg) = approval_pending_badge_colors(&p, dangerous);
                    let surface = blend_over(badge_bg, p.bg_1);
                    let ratio = wcag_contrast(badge_fg, surface);
                    assert!(
                        ratio >= 4.5,
                        "approval badge (dangerous={dangerous}) on {theme:?} has contrast {ratio:.2} < 4.5"
                    );
                }

                // Command text (ink_1 on bg_2) and folded turn text (ink_1 / ink_3 on bg_1)
                assert!(wcag_contrast(p.ink_1, p.bg_2) >= 4.5);
                assert!(wcag_contrast(p.ink_1, p.bg_1) >= 4.5);
                assert!(wcag_contrast(p.ink_3, p.bg_1) >= 4.5);
            }
        }
    }
}
