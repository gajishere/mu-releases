use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;
use std::time::{Duration, Instant};

use crate::model::{ApprovalRequest, FlightEntry, MarkdownSegment, split_markdown_code_blocks};
use crate::ui::layout::BASE_TRANSCRIPT_TURN_GAP_PX;

/// Distance from the bottom (px) within which streaming output keeps auto-following.
/// Kept slightly wider than `LATEST_PILL_THRESHOLD_PX` (~2-3 lines) so minor growth or
/// scroll jitter near the end does not unintentionally detach streaming follow.
pub const AUTO_FOLLOW_THRESHOLD_PX: f32 = 56.0;

/// Distance from the bottom (px) beyond which the "Latest" jump pill is displayed
/// (matching the original Mu dock threshold).
pub const LATEST_PILL_THRESHOLD_PX: f32 = 28.0;

/// Padding above a jumped-to user prompt so it does not hug the top edge.
pub const NAV_TOP_PADDING_PX: f32 = 20.0;

/// Delay (ms) after an approval card first renders or its button row moves/resizes
/// during which its action buttons ignore clicks.
pub const APPROVAL_ARM_DELAY_MS: u64 = 350;

/// Minimum window-space origin or size delta (px) on the approval button row that
/// restarts the arming delay.
pub const APPROVAL_BOUNDS_EPS_PX: f32 = 0.5;

/// Small subpixel tolerance (px) when checking whether the approval button row fits inside
/// the scroll viewport so fractional DPI rounding does not falsely mark fully visible buttons
/// as clipped.
const VIEWPORT_EDGE_EPS_PX: f32 = 0.5;

/// Maximum outer height (px) for the inline approval command block so the card header,
/// scrollable command preview, and action buttons always remain visible together inside an
/// 800px-tall window.
pub const APPROVAL_CMD_MAX_HEIGHT_PX: f32 = 220.0;

/// Line height (px) for monospace lines inside the inline approval command block.
pub const APPROVAL_CMD_LINE_HEIGHT_PX: f32 = 18.0;

/// Vertical chrome (px) around command lines inside the inline approval command block
/// (`py_2` = 16px top+bottom padding + `border_1` = 2px top+bottom border).
pub const APPROVAL_CMD_VERTICAL_CHROME_PX: f32 = 18.0;

/// Pure layout sizing decision for the inline approval command preview box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ApprovalCommandBoxLayout {
    pub line_count: usize,
    pub natural_height_px: f32,
    pub outer_height_px: f32,
    pub scrolls_vertically: bool,
}

/// Splits an approval command string into display lines, normalizing `\r\n` endings.
pub fn split_approval_command_lines(command: &str) -> Vec<&str> {
    let lines: Vec<&str> = command
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect();
    if lines.is_empty() { vec![""] } else { lines }
}

/// Computes the capped outer height and vertical-scroll state for the inline approval command block.
pub fn approval_command_box_layout(command: &str) -> ApprovalCommandBoxLayout {
    let line_count = split_approval_command_lines(command).len().max(1);
    let natural_height_px =
        (line_count as f32) * APPROVAL_CMD_LINE_HEIGHT_PX + APPROVAL_CMD_VERTICAL_CHROME_PX;
    let scrolls_vertically = natural_height_px > APPROVAL_CMD_MAX_HEIGHT_PX;
    let outer_height_px = natural_height_px.min(APPROVAL_CMD_MAX_HEIGHT_PX);
    ApprovalCommandBoxLayout {
        line_count,
        natural_height_px,
        outer_height_px,
        scrolls_vertically,
    }
}

/// Window-space rectangle recorded for the approval button row to detect any layout shift.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Identifies one of the three inline approval action buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalButton {
    Deny,
    Approve,
    ApproveAndBypass,
}

/// Recorded mouse-down on an armed approval button; mouse-up resolves only on an exact match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArmedButtonPress {
    pub session_id: String,
    pub request_id: String,
    pub button: ApprovalButton,
}

/// Pure scroll policy: returns true when the viewport is near the bottom of the transcript.
/// In GPUI `ScrollHandle`, `offset_y` is `<= 0.0` (`0.0` at top, `-max_offset_y` at bottom).
pub fn is_near_bottom(offset_y: f32, max_offset_y: f32, threshold_px: f32) -> bool {
    if max_offset_y <= 1.0 {
        return true;
    }
    let distance_from_bottom = (max_offset_y + offset_y).max(0.0);
    distance_from_bottom <= threshold_px
}

/// Auto-follow during streaming ONLY when the user has not scrolled away and is near the end.
pub fn should_auto_follow(auto_follow_enabled: bool, offset_y: f32, max_offset_y: f32) -> bool {
    auto_follow_enabled && is_near_bottom(offset_y, max_offset_y, AUTO_FOLLOW_THRESHOLD_PX)
}

/// Outcome of evaluating streaming output against current transcript scroll/animation/drag state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamingFollowUpdate {
    pub auto_follow_enabled: bool,
    pub queue_follow_scroll: bool,
}

/// Pure decision for updating auto-follow state when streaming output arrives.
///
/// - While the user holds the mouse button down on the transcript or scrollbar (`user_pointer_down`),
///   auto-follow is suspended so dragging near the bottom never snaps back; follow is re-decided on
///   mouse-up.
/// - While a programmatic scroll animation is in flight (`scroll_anim_in_flight`), streaming events
///   do NOT disable `auto_follow_enabled` even when the current offset has not yet reached the
///   bottom (e.g. during a "Latest" or "Decision" smooth scroll animation), nor do they queue a
///   competing instant snap.
/// - Otherwise, follow only when enabled and near the bottom; if scrolled away, disable follow.
pub fn decide_streaming_auto_follow(
    auto_follow_enabled: bool,
    scroll_anim_in_flight: bool,
    user_pointer_down: bool,
    offset_y: f32,
    max_offset_y: f32,
) -> StreamingFollowUpdate {
    if user_pointer_down || scroll_anim_in_flight {
        return StreamingFollowUpdate {
            auto_follow_enabled,
            queue_follow_scroll: false,
        };
    }
    if should_auto_follow(auto_follow_enabled, offset_y, max_offset_y) {
        StreamingFollowUpdate {
            auto_follow_enabled: true,
            queue_follow_scroll: true,
        }
    } else if !is_near_bottom(offset_y, max_offset_y, AUTO_FOLLOW_THRESHOLD_PX) {
        StreamingFollowUpdate {
            auto_follow_enabled: false,
            queue_follow_scroll: false,
        }
    } else {
        StreamingFollowUpdate {
            auto_follow_enabled,
            queue_follow_scroll: false,
        }
    }
}

/// Re-evaluates auto-follow when the user releases the mouse button after interacting with the
/// transcript or dragging the scrollbar thumb.
pub fn next_auto_follow_after_pointer_release(offset_y: f32, max_offset_y: f32) -> bool {
    is_near_bottom(offset_y, max_offset_y, AUTO_FOLLOW_THRESHOLD_PX)
}

/// Pure arming decision for inline approval card buttons: returns `true` only once at least
/// `APPROVAL_ARM_DELAY_MS` have elapsed since `armed_from` (first render of `(session_id, request_id)`
/// or the latest programmatic scroll that moved the card).
pub fn is_approval_armed(armed_from: Option<Instant>, now: Instant) -> bool {
    let Some(since) = armed_from else {
        return false;
    };
    now.saturating_duration_since(since) >= Duration::from_millis(APPROVAL_ARM_DELAY_MS)
}

/// Remaining duration until an approval card's buttons become armed.
pub fn approval_arm_remaining(armed_from: Option<Instant>, now: Instant) -> Duration {
    let delay = Duration::from_millis(APPROVAL_ARM_DELAY_MS);
    let Some(since) = armed_from else {
        return delay;
    };
    delay.saturating_sub(now.saturating_duration_since(since))
}

/// Returns true when the approval button row moved or resized by more than
/// `APPROVAL_BOUNDS_EPS_PX` versus the previous frame's window-space bounds.
pub fn approval_bounds_changed(prev: Option<WindowRect>, current: WindowRect) -> bool {
    let Some(prev) = prev else {
        return false;
    };
    (current.x - prev.x).abs() > APPROVAL_BOUNDS_EPS_PX
        || (current.y - prev.y).abs() > APPROVAL_BOUNDS_EPS_PX
        || (current.width - prev.width).abs() > APPROVAL_BOUNDS_EPS_PX
        || (current.height - prev.height).abs() > APPROVAL_BOUNDS_EPS_PX
}

/// Records an approval button press on mouse-down only while armed.
pub fn record_approval_mouse_down(
    session_id: &str,
    request_id: &str,
    button: ApprovalButton,
    armed: bool,
) -> Option<ArmedButtonPress> {
    if !armed {
        return None;
    }
    Some(ArmedButtonPress {
        session_id: session_id.to_string(),
        request_id: request_id.to_string(),
        button,
    })
}

/// Resolves an approval on mouse-up only when still armed and matching the pressed button and request.
pub fn should_resolve_approval_mouse_up(
    pressed: Option<&ArmedButtonPress>,
    session_id: &str,
    request_id: &str,
    button: ApprovalButton,
    armed: bool,
) -> bool {
    if !armed {
        return false;
    }
    matches!(
        pressed,
        Some(p) if p.session_id == session_id && p.request_id == request_id && p.button == button
    )
}

/// Drops any stored arm entry other than `(active_session_id, pending_request_id)`, and clears
/// everything when the card was not rendered in the previous frame so a reappearing card always
/// starts a fresh arming delay. Returns true if the active entry survived.
pub fn reconcile_approval_arm_entries(
    armed_from: &mut HashMap<(String, String), Instant>,
    active_session_id: &str,
    pending_request_id: Option<&str>,
    card_rendered_prev_frame: bool,
) -> bool {
    let Some(req_id) = pending_request_id else {
        armed_from.clear();
        return false;
    };
    if !card_rendered_prev_frame {
        armed_from.clear();
        return false;
    }
    armed_from.retain(|(sid, rid), _| sid == active_session_id && rid == req_id);
    armed_from.contains_key(&(active_session_id.to_string(), req_id.to_string()))
}

/// Clamps `value` to `[0.0, max]`, treating NaN or negative `max` as `0.0` so `clamp` cannot panic.
pub fn clamp_non_negative(value: f32, max: f32) -> f32 {
    let safe_max = if max.is_finite() && max > 0.0 {
        max
    } else {
        0.0
    };
    if !value.is_finite() {
        return 0.0;
    }
    value.clamp(0.0, safe_max)
}

/// Compute the next auto-follow state immediately after a user scroll event.
/// In GPUI, scrolling UP toward earlier messages produces a positive `scroll_delta_y`
/// (`scroll_offset.y += delta_y` moves closer to `0.0`). Any upward scroll stops auto-follow
/// immediately; scrolling back near the bottom resumes it.
pub fn next_auto_follow_after_scroll(
    current_offset_y: f32,
    max_offset_y: f32,
    scroll_delta_y: f32,
) -> bool {
    // A glide starts and ends with steps smaller than a pixel.
    if scroll_delta_y > 0. {
        return false;
    }
    is_near_bottom(current_offset_y, max_offset_y, AUTO_FOLLOW_THRESHOLD_PX)
}

/// Smooth programmatic navigation is enabled only when neither reduced motion nor Instant feel is active.
pub fn should_animate_scroll(reduced_motion: bool, instant_feel: bool) -> bool {
    !reduced_motion && !instant_feel
}

/// Cubic ease-out interpolation for smooth programmatic transcript navigation.
pub fn interpolate_scroll_y(start_y: f32, target_y: f32, progress: f32) -> f32 {
    let t = progress.clamp(0.0, 1.0);
    let eased = 1.0 - (1.0 - t).powi(3);
    start_y + (target_y - start_y) * eased
}

/// Returns whether the "Latest" jump pill should be shown.
pub fn show_latest_nav_button(has_entries: bool, offset_y: f32, max_offset_y: f32) -> bool {
    has_entries
        && max_offset_y > 24.0
        && !is_near_bottom(offset_y, max_offset_y, LATEST_PILL_THRESHOLD_PX)
}

/// Returns whether the "Decision" jump pill should be shown above the composer:
/// strictly only while an approval is pending AND its action button row is not fully visible
/// in the transcript viewport.
pub fn show_decision_nav_button(
    has_pending_approval: bool,
    measured_buttons_bounds: Option<(f32, f32)>,
    scroll_offset_y: f32,
    viewport_h: f32,
) -> bool {
    should_show_approval_sticky_notice(
        has_pending_approval,
        measured_buttons_bounds,
        scroll_offset_y,
        viewport_h,
    )
}

/// Given content-space top Y coordinates of user `Prompt` entries in transcript order,
/// the current GPUI scroll `offset_y` (`<= 0.0`), and `max_offset_y` (`>= 0.0`),
/// returns the target scroll `offset_y` (`<= 0.0`) to jump up to the previous user message,
/// or `None` if no user message lies above the current viewport position.
#[cfg_attr(not(test), allow(dead_code))]
pub fn select_earlier_user_message_scroll_y(
    user_message_tops: &[f32],
    current_offset_y: f32,
    max_offset_y: f32,
) -> Option<f32> {
    let safe_max = if max_offset_y.is_finite() && max_offset_y > 0.0 {
        max_offset_y
    } else {
        0.0
    };
    if safe_max <= 1.0 || user_message_tops.is_empty() {
        return None;
    }
    let viewport_top = clamp_non_negative(-current_offset_y, safe_max);
    let threshold = viewport_top - 8.0;
    if threshold <= 0.0 {
        return None;
    }

    for (pos, &top_y) in user_message_tops.iter().enumerate().rev() {
        if !top_y.is_finite() {
            continue;
        }
        let landing_top = if pos == 0 && top_y <= NAV_TOP_PADDING_PX + 12.0 {
            0.0
        } else {
            (top_y - NAV_TOP_PADDING_PX).max(0.0)
        };
        if landing_top < threshold {
            return Some(-clamp_non_negative(landing_top, safe_max));
        }
    }

    None
}

/// Computes the GPUI scroll `offset_y` (`<= 0.0`) to frame an approval card inside the viewport.
/// Centers the card vertically when it fits; when taller than the viewport, targets the button
/// row (falling back to the card bottom) so the action buttons end fully in view.
pub fn compute_target_scroll_y_for_card(
    card_top: f32,
    card_bottom: f32,
    buttons_bounds: Option<(f32, f32)>,
    viewport_h: f32,
    max_offset_y: f32,
) -> f32 {
    let safe_max = if max_offset_y.is_finite() && max_offset_y > 0.0 {
        max_offset_y
    } else {
        0.0
    };
    if safe_max <= 0.0 {
        return 0.0;
    }
    let card_h = (card_bottom - card_top).max(0.0);
    let desired_top = if viewport_h > 0.0 && card_h < viewport_h {
        let card_center = card_top + card_h * 0.5;
        card_center - viewport_h * 0.5
    } else if viewport_h > 0.0 {
        if let Some((buttons_top, buttons_bottom)) = buttons_bounds {
            let buttons_h = (buttons_bottom - buttons_top).max(0.0);
            let pad = NAV_TOP_PADDING_PX.min((viewport_h - buttons_h).max(0.0) * 0.5);
            buttons_bottom + pad - viewport_h
        } else {
            card_bottom + NAV_TOP_PADDING_PX - viewport_h
        }
    } else {
        buttons_bounds.map(|(bt, _)| bt).unwrap_or(card_top) - NAV_TOP_PADDING_PX
    };
    -clamp_non_negative(desired_top, safe_max)
}

/// Returns true when the approval card's action button row (measured in content-space Y
/// relative to the scroll viewport top) is fully inside `[0.0, viewport_h]` at
/// `scroll_offset_y` (`<= 0.0`).
pub fn is_approval_card_visible(
    buttons_top: f32,
    buttons_bottom: f32,
    scroll_offset_y: f32,
    viewport_h: f32,
) -> bool {
    if viewport_h <= 0.0 || buttons_bottom <= buttons_top {
        return false;
    }
    let screen_top = buttons_top + scroll_offset_y;
    let screen_bottom = buttons_bottom + scroll_offset_y;
    screen_top >= -VIEWPORT_EDGE_EPS_PX && screen_bottom <= viewport_h + VIEWPORT_EDGE_EPS_PX
}

/// Decides whether the compact sticky "Approval needed" notice above the composer should show.
/// Before the first paint (`measured_buttons_bounds == None`), the card is treated as not
/// visible so the notice stays shown until measured bounds confirm the button row is in view.
pub fn should_show_approval_sticky_notice(
    has_pending_approval: bool,
    measured_buttons_bounds: Option<(f32, f32)>,
    scroll_offset_y: f32,
    viewport_h: f32,
) -> bool {
    if !has_pending_approval {
        return false;
    }
    match measured_buttons_bounds {
        Some((buttons_top, buttons_bottom)) if viewport_h > 0.0 => {
            !is_approval_card_visible(buttons_top, buttons_bottom, scroll_offset_y, viewport_h)
        }
        _ => true,
    }
}

fn tool_matches_approval_text(tool_target: &str, needle: &str) -> bool {
    let target = tool_target.trim();
    let query = needle.trim();
    if target.is_empty() || query.is_empty() {
        return false;
    }
    if target == query {
        return true;
    }
    let min_len = target.len().min(query.len());
    min_len >= 3 && (target.contains(query) || query.contains(target))
}

/// Determines whether the session's newest turn hosts a pending `ApprovalRequest`,
/// reusing a precomputed `newest_turn_idx` to avoid redundant reverse scans.
pub fn find_approval_host_turn_with_newest(
    entries: &[FlightEntry],
    newest_turn_idx: Option<usize>,
    request: &ApprovalRequest,
) -> Option<usize> {
    let newest_idx = newest_turn_idx?;
    let FlightEntry::AgentTurn { tools, .. } = entries.get(newest_idx)? else {
        return None;
    };

    let req_id = request.id.trim();
    if !req_id.is_empty() && tools.iter().any(|t| !t.id.is_empty() && t.id == req_id) {
        return Some(newest_idx);
    }

    let query = if !request.command.trim().is_empty() {
        request.command.trim()
    } else {
        request.title.trim()
    };
    if !query.is_empty()
        && tools
            .iter()
            .any(|t| tool_matches_approval_text(&t.target, query))
    {
        return Some(newest_idx);
    }

    None
}

/// Determines whether the session's newest turn hosts a pending `ApprovalRequest`.
///
/// Only the newest conversational turn (`newest_turn_index`, ignoring trailing `SystemNote`s)
/// may host the card, and only when it is a `FlightEntry::AgentTurn` whose tool calls match:
/// 1. Exact `tool.id == request.id` (when `request.id` is non-empty), or
/// 2. Tool call `target` matching `request.command` (or `request.title` when `command` is empty).
///
/// Never attaches to an older turn; returns `None` otherwise so the approval card renders at
/// the end of the transcript.
pub fn find_approval_host_turn(
    entries: &[FlightEntry],
    request: &ApprovalRequest,
) -> Option<usize> {
    find_approval_host_turn_with_newest(entries, newest_turn_index(entries), request)
}

/// Scoped in-memory key for a folded turn, matching the `code-{sid}-{idx}-{seg}` convention.
pub fn turn_fold_key(session_id: &str, entry_idx: usize) -> String {
    format!("turn-{session_id}-{entry_idx}")
}

/// Index of the newest conversational turn (`Prompt` or `AgentTurn`), ignoring trailing `SystemNote`s.
pub fn newest_turn_index(entries: &[FlightEntry]) -> Option<usize> {
    entries
        .iter()
        .rposition(|e| matches!(e, FlightEntry::Prompt { .. } | FlightEntry::AgentTurn { .. }))
}

/// O(1) fold eligibility check reusing a frame-precomputed `newest_turn_idx`.
pub fn is_turn_foldable_with_newest(
    entries: &[FlightEntry],
    idx: usize,
    newest_turn_idx: Option<usize>,
    approval_host_turn: Option<usize>,
) -> bool {
    let Some(entry) = entries.get(idx) else {
        return false;
    };
    if !matches!(
        entry,
        FlightEntry::Prompt { .. } | FlightEntry::AgentTurn { .. }
    ) {
        return false;
    }
    if newest_turn_idx == Some(idx) {
        return false;
    }
    if matches!(entry, FlightEntry::AgentTurn { streaming: true, .. }) {
        return false;
    }
    if approval_host_turn == Some(idx) {
        return false;
    }
    true
}

/// A turn can be folded only if it is an older `Prompt` or finished `AgentTurn` that is NOT:
/// - the newest turn in the session,
/// - currently streaming, or
/// - hosting a pending approval request.
pub fn is_turn_foldable(
    entries: &[FlightEntry],
    idx: usize,
    approval_host_turn: Option<usize>,
) -> bool {
    is_turn_foldable_with_newest(entries, idx, newest_turn_index(entries), approval_host_turn)
}

/// O(1) effective folded check reusing `newest_turn_idx` and short-circuiting with zero
/// heap allocation when no turns are folded.
pub fn is_turn_effectively_folded_with_newest(
    folded_turns: &HashSet<String>,
    session_id: &str,
    entries: &[FlightEntry],
    idx: usize,
    newest_turn_idx: Option<usize>,
    approval_host_turn: Option<usize>,
) -> bool {
    if folded_turns.is_empty() {
        return false;
    }
    is_turn_foldable_with_newest(entries, idx, newest_turn_idx, approval_host_turn)
        && folded_turns.contains(&turn_fold_key(session_id, idx))
}

/// Effective folded state: enforces fold eligibility so an ineligible turn (newest, streaming,
/// or holding a pending approval) is never rendered folded even if an entry existed in `folded_turns`.
#[cfg_attr(not(test), allow(dead_code))]
pub fn is_turn_effectively_folded(
    folded_turns: &HashSet<String>,
    session_id: &str,
    entries: &[FlightEntry],
    idx: usize,
    approval_host_turn: Option<usize>,
) -> bool {
    if folded_turns.is_empty() {
        return false;
    }
    is_turn_foldable(entries, idx, approval_host_turn)
        && folded_turns.contains(&turn_fold_key(session_id, idx))
}

/// Applies a fold toggle for `(session_id, idx)` given precomputed fold eligibility.
pub fn apply_turn_fold_toggle(
    folded_turns: &mut HashSet<String>,
    session_id: &str,
    idx: usize,
    foldable: bool,
) -> bool {
    let key = turn_fold_key(session_id, idx);
    if !foldable {
        folded_turns.remove(&key);
        return false;
    }
    if folded_turns.remove(&key) {
        false
    } else {
        folded_turns.insert(key);
        true
    }
}

/// Toggles folded state for an eligible turn and returns the new folded state.
/// Ineligible turns are never added to `folded_turns` (and any stale key is removed).
#[allow(dead_code)]
pub fn toggle_turn_folded(
    folded_turns: &mut HashSet<String>,
    session_id: &str,
    entries: &[FlightEntry],
    idx: usize,
    approval_host_turn: Option<usize>,
) -> bool {
    let foldable = is_turn_foldable(entries, idx, approval_host_turn);
    apply_turn_fold_toggle(folded_turns, session_id, idx, foldable)
}

fn turn_key_matches_truncated_range(key: &str, session_id: &str, from_entry_idx: usize) -> bool {
    let prefix = format!("turn-{session_id}-");
    let Some(rest) = key.strip_prefix(&prefix) else {
        return false;
    };
    rest.parse::<usize>()
        .is_ok_and(|idx| idx >= from_entry_idx)
}

/// Permanently removes fold state for a turn hosting a pending approval so it remains expanded
/// after the approval resolves until the user explicitly folds it again.
pub fn clear_fold_for_approval_host(
    folded_turns: &mut HashSet<String>,
    session_id: &str,
    approval_host_turn: Option<usize>,
) -> bool {
    let Some(host_idx) = approval_host_turn else {
        return false;
    };
    folded_turns.remove(&turn_fold_key(session_id, host_idx))
}

/// Clears fold state for entries `>= from_entry_idx` in `session_id` (used on `revert_to_checkpoint`).
pub fn clear_turn_fold_state_from(
    folded_turns: &mut HashSet<String>,
    session_id: &str,
    from_entry_idx: usize,
) {
    folded_turns.retain(|k| !turn_key_matches_truncated_range(k, session_id, from_entry_idx));
}

/// Clears all fold state belonging to `session_id` (used when deleting a session).
pub fn clear_turn_fold_state_for_session(folded_turns: &mut HashSet<String>, session_id: &str) {
    let prefix = format!("turn-{session_id}-");
    folded_turns.retain(|k| !k.starts_with(&prefix));
}

/// Structured one-line summary shown when an older turn is folded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnFoldSummary {
    pub role: String,
    pub first_line: String,
    pub tool_count: usize,
}

impl TurnFoldSummary {
    /// Formats a plain one-line representation combining role, first line, and tool call count.
    #[allow(dead_code)]
    pub fn one_line(&self) -> String {
        match format_tool_call_count(self.tool_count) {
            Some(tools) => format!("{} · {} · {}", self.role, self.first_line, tools),
            None => format!("{} · {}", self.role, self.first_line),
        }
    }
}

pub fn format_tool_call_count(tool_count: usize) -> Option<String> {
    match tool_count {
        0 => None,
        1 => Some("1 tool".to_string()),
        n => Some(format!("{n} tools")),
    }
}

fn clean_first_line(raw: &str, max_chars: usize) -> Option<String> {
    let first = raw
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())?;
    let stripped = first
        .trim_start_matches('#')
        .trim_start_matches('>')
        .trim();
    let candidate = if stripped.is_empty() { first } else { stripped };
    let collapsed: String = candidate.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }
    if collapsed.chars().count() > max_chars {
        let mut s: String = collapsed.chars().take(max_chars.saturating_sub(1)).collect();
        s.push('…');
        Some(s)
    } else {
        Some(collapsed)
    }
}

/// Produces the one-line fold summary (role, first line, count of tool calls) for a turn entry.
/// Returns `None` for `FlightEntry::SystemNote`.
pub fn summarize_turn_for_fold(entry: &FlightEntry) -> Option<TurnFoldSummary> {
    match entry {
        FlightEntry::Prompt { text, .. } => Some(TurnFoldSummary {
            role: "You".to_string(),
            first_line: clean_first_line(text, 140)
                .unwrap_or_else(|| "(empty message)".to_string()),
            tool_count: 0,
        }),
        FlightEntry::AgentTurn {
            role,
            worker_badge,
            body,
            tools,
            thought_text,
            ..
        } => {
            let role_label = if let Some(b) = worker_badge {
                format!("{role} {b}")
            } else {
                role.clone()
            };
            let first_line = clean_first_line(body, 140)
                .or_else(|| {
                    tools.first().map(|t| {
                        let summary = format!("{} {}", t.verb, t.target);
                        clean_first_line(&summary, 140).unwrap_or(summary)
                    })
                })
                .or_else(|| clean_first_line(thought_text, 140))
                .unwrap_or_else(|| "(empty response)".to_string());
            Some(TurnFoldSummary {
                role: role_label,
                first_line,
                tool_count: tools.len(),
            })
        }
        FlightEntry::SystemNote { .. } => None,
    }
}

// ---------------------------------------------------------------------------
// Virtualized transcript viewport & sparse measured-height index
// ---------------------------------------------------------------------------

/// Default estimated outer height (px) for an unmeasured transcript entry.
pub const DEFAULT_ENTRY_HEIGHT_PX: f32 = 120.0;

/// Lower clamp (px) for measured entry heights so prefix sums stay strictly monotonic.
pub const MIN_MEASURED_ENTRY_HEIGHT_PX: f32 = 16.0;

/// Overscan (px) mounted above and below the viewport so wheel scrolling and text selection
/// stay smooth without materializing distant offscreen rows.
pub const VIRTUAL_OVERSCAN_PX: f32 = 640.0;

/// Fallback viewport height (px) used before GPUI reports the first layout bounds.
pub const DEFAULT_VIEWPORT_HEIGHT_PX: f32 = 900.0;

/// Ignore subpixel layout noise (px) when recording measured entry heights.
pub const HEIGHT_CHANGE_EPS_PX: f32 = 0.5;

/// Upper bound on stored per-row measured heights so memory stays strictly bounded even if
/// a user scrolls across tens of thousands of entries.
pub const MAX_MEASURED_HEIGHT_ENTRIES: usize = 4096;

/// Top padding (px) of the transcript scroll content wrapper (`.py_6()`).
pub const TRANSCRIPT_CONTENT_PAD_TOP_PX: f32 = 24.0;

/// Approximate height + flex gap (px) of the `"Show earlier messages"` pill when `window_start > 0`.
pub const SHOW_EARLIER_CHROME_STRIDE_PX: f32 = 52.0;

/// Controls which part of `window_start..total_entries` a viewport plan anchors to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewportAnchor {
    /// Plan visible rows around the current `scroll_offset_y`.
    Offset,
    /// Anchor to the top of `window_start..total_entries` (e.g. search-result reveal).
    Top,
    /// Anchor to the bottom of `window_start..total_entries` (e.g. first display, session
    /// switch, prompt submit, or active tail auto-follow).
    Tail,
}

/// Output of `TranscriptHeightIndex::plan_viewport`: exact entry slice to materialize and
/// top/bottom spacer heights matching GPUI's `.gap_6()` column spacing.
#[derive(Debug, Clone, PartialEq)]
pub struct VirtualTranscriptPlan {
    pub window_start: usize,
    pub total_entries: usize,
    /// Half-open entry range `[start, end)` rendered this frame (`window_start..=total_entries`).
    pub visible_range: Range<usize>,
    /// First entry intersecting the visible viewport (excluding leading overscan).
    /// Entries strictly before this index trigger scroll-anchor compensation when measured.
    pub first_viewport_idx: usize,
    /// Spacer height (px) emitted BEFORE `visible_range` only when `visible_range.start > window_start`.
    pub top_spacer_px: Option<f32>,
    /// Spacer height (px) emitted AFTER `visible_range` only when `visible_range.end < total_entries`.
    pub bottom_spacer_px: Option<f32>,
    /// Content-space Y offset (px) from scroll container top to entry `window_start`.
    pub header_offset_px: f32,
}

/// Result of recording a measured height into `TranscriptHeightIndex`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeightRecordResult {
    /// `new_height - previous_height` for `entry_idx` (`0.0` if unchanged within epsilon).
    pub delta_px: f32,
    /// If the cache exceeded `MAX_MEASURED_HEIGHT_ENTRIES`, `(evicted_idx, evicted_delta_px)`
    /// where `evicted_delta_px = default_height - old_evicted_height`.
    pub evicted: Option<(usize, f32)>,
}

impl HeightRecordResult {
    pub const fn unchanged() -> Self {
        Self {
            delta_px: 0.0,
            evicted: None,
        }
    }
}

/// Sparse measured-height index with lazy `f64` prefix sums.
///
/// Unmeasured entries contribute a uniform `default_height_px` without allocating per-entry
/// storage, so first display, session switches, search reveals, and scrolling stay `O(log K)`
/// (where `K <= MAX_MEASURED_HEIGHT_ENTRIES` is the count of rows actually visited) regardless
/// of whether the thread holds 1k, 10k, or 100k entries.
#[derive(Debug, Clone)]
pub struct TranscriptHeightIndex {
    gap_px: f32,
    default_height_px: f32,
    measured: BTreeMap<usize, f32>,
    prefix_dirty: bool,
    prefix_indices: Vec<usize>,
    prefix_deltas: Vec<f64>,
}

impl Default for TranscriptHeightIndex {
    fn default() -> Self {
        Self::new(BASE_TRANSCRIPT_TURN_GAP_PX, DEFAULT_ENTRY_HEIGHT_PX)
    }
}

impl TranscriptHeightIndex {
    pub fn new(gap_px: f32, default_height_px: f32) -> Self {
        Self {
            gap_px: gap_px.max(0.0),
            default_height_px: default_height_px.max(MIN_MEASURED_ENTRY_HEIGHT_PX),
            measured: BTreeMap::new(),
            prefix_dirty: false,
            prefix_indices: Vec::new(),
            prefix_deltas: vec![0.0],
        }
    }

    pub fn clear(&mut self) {
        if self.measured.is_empty() {
            return;
        }
        self.measured.clear();
        self.prefix_indices.clear();
        self.prefix_deltas.clear();
        self.prefix_deltas.push(0.0);
        self.prefix_dirty = false;
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn measured_count(&self) -> usize {
        self.measured.len()
    }

    /// Removes measured heights for truncated entries (`idx >= from_entry_idx`).
    pub fn truncate_from(&mut self, from_entry_idx: usize) {
        let before = self.measured.len();
        self.measured.split_off(&from_entry_idx);
        if self.measured.len() != before {
            self.prefix_dirty = true;
        }
    }

    #[inline]
    pub fn height_of(&self, entry_idx: usize) -> f32 {
        self.measured
            .get(&entry_idx)
            .copied()
            .unwrap_or(self.default_height_px)
    }

    #[inline]
    fn stride_f64(&self) -> f64 {
        (self.default_height_px + self.gap_px) as f64
    }

    fn ensure_prefix(&mut self) {
        if !self.prefix_dirty {
            return;
        }
        self.prefix_indices.clear();
        self.prefix_deltas.clear();
        self.prefix_indices.reserve(self.measured.len());
        self.prefix_deltas.reserve(self.measured.len() + 1);
        self.prefix_deltas.push(0.0);
        let default_h = self.default_height_px as f64;
        let mut acc = 0.0f64;
        for (&idx, &h) in &self.measured {
            self.prefix_indices.push(idx);
            acc += (h as f64) - default_h;
            self.prefix_deltas.push(acc);
        }
        self.prefix_dirty = false;
    }

    /// Records the actual painted height of `entry_idx`. Returns the height delta relative
    /// to its previous height (or `0.0` if within `HEIGHT_CHANGE_EPS_PX`).
    pub fn record_measured_height(
        &mut self,
        entry_idx: usize,
        measured_height_px: f32,
        viewport_center_idx: usize,
    ) -> HeightRecordResult {
        if !measured_height_px.is_finite() || measured_height_px <= 0.0 {
            return HeightRecordResult::unchanged();
        }
        let h = measured_height_px.max(MIN_MEASURED_ENTRY_HEIGHT_PX);
        let old_h = self.height_of(entry_idx);
        let delta_px = h - old_h;
        if delta_px.abs() <= HEIGHT_CHANGE_EPS_PX {
            return HeightRecordResult::unchanged();
        }
        self.measured.insert(entry_idx, h);
        self.prefix_dirty = true;

        let mut evicted = None;
        if self.measured.len() > MAX_MEASURED_HEIGHT_ENTRIES {
            let first_k = self.measured.first_key_value().map(|(&k, _)| k);
            let last_k = self.measured.last_key_value().map(|(&k, _)| k);
            let evict_key = match (first_k, last_k) {
                (Some(a), Some(b)) => {
                    if a.abs_diff(viewport_center_idx) >= b.abs_diff(viewport_center_idx) {
                        Some(a)
                    } else {
                        Some(b)
                    }
                }
                (Some(a), None) => Some(a),
                _ => None,
            };
            if let Some(k) = evict_key
                && k != entry_idx
                && let Some(old_evicted_h) = self.measured.remove(&k)
            {
                evicted = Some((k, self.default_height_px - old_evicted_h));
            }
        }

        HeightRecordResult { delta_px, evicted }
    }

    /// Content-space Y top of `entry_idx` relative to entry `window_start` (`0.0` at `window_start`).
    /// Includes inter-entry flex gaps for entries in `[window_start, entry_idx)`.
    pub fn row_top_f64(&mut self, window_start: usize, entry_idx: usize) -> f64 {
        if entry_idx <= window_start {
            return 0.0;
        }
        self.ensure_prefix();
        let start_pos = self.prefix_indices.partition_point(|&m| m < window_start);
        let end_pos = self.prefix_indices.partition_point(|&m| m < entry_idx);
        let delta_sum = self.prefix_deltas[end_pos] - self.prefix_deltas[start_pos];
        ((entry_idx - window_start) as f64) * self.stride_f64() + delta_sum
    }

    /// Total content height (px) of entries `[window_start, total_entries)` including the
    /// `(count - 1) * gap_px` inter-entry flex gaps (excluding outer padding).
    pub fn total_height_f64(&mut self, window_start: usize, total_entries: usize) -> f64 {
        if window_start >= total_entries {
            return 0.0;
        }
        (self.row_top_f64(window_start, total_entries) - self.gap_px as f64).max(0.0)
    }

    /// Returns the index of the entry in `[window_start, total_entries)` whose vertical slot
    /// `[row_top(i), row_top(i + 1))` contains `y_px` (clamped to `[window_start, total_entries - 1]`).
    /// Runs in `O(log K)` time, completely independent of `total_entries`.
    pub fn entry_at_y(&mut self, window_start: usize, total_entries: usize, y_px: f64) -> usize {
        if window_start >= total_entries {
            return window_start.min(total_entries);
        }
        if !y_px.is_finite() || y_px <= 0.0 {
            return window_start;
        }
        self.ensure_prefix();
        let stride = self.stride_f64();
        let start_pos = self.prefix_indices.partition_point(|&m| m < window_start);
        let end_pos = self.prefix_indices.partition_point(|&m| m < total_entries);
        let start_delta = self.prefix_deltas[start_pos];

        // Binary search measured rows in [start_pos, end_pos) for the first whose next_top > y_px.
        let mut lo = start_pos;
        let mut hi = end_pos;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let m_idx = self.prefix_indices[mid];
            let m_next_top = ((m_idx + 1 - window_start) as f64) * stride
                + (self.prefix_deltas[mid + 1] - start_delta);
            if m_next_top <= y_px {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }

        if lo < end_pos {
            let m_idx = self.prefix_indices[lo];
            let m_top =
                ((m_idx - window_start) as f64) * stride + (self.prefix_deltas[lo] - start_delta);
            if y_px >= m_top {
                return m_idx;
            }
        }

        let gap_start_idx = if lo > start_pos {
            self.prefix_indices[lo - 1] + 1
        } else {
            window_start
        };
        let gap_end_idx = if lo < end_pos {
            self.prefix_indices[lo]
        } else {
            total_entries
        };
        let gap_start_y = if lo > start_pos {
            ((gap_start_idx - window_start) as f64) * stride + (self.prefix_deltas[lo] - start_delta)
        } else {
            0.0
        };

        let rel = ((y_px - gap_start_y).max(0.0) / stride).floor() as usize;
        let max_idx = gap_end_idx.saturating_sub(1).max(gap_start_idx);
        (gap_start_idx.saturating_add(rel))
            .min(max_idx)
            .min(total_entries - 1)
    }

    /// Computes the exact bounded entry slice and spacer heights for the current frame.
    #[allow(clippy::too_many_arguments)]
    pub fn plan_viewport(
        &mut self,
        window_start: usize,
        total_entries: usize,
        scroll_offset_y: f32,
        viewport_height_px: f32,
        header_offset_px: f32,
        overscan_px: f32,
        anchor: ViewportAnchor,
    ) -> VirtualTranscriptPlan {
        if total_entries == 0 || window_start >= total_entries {
            return VirtualTranscriptPlan {
                window_start: window_start.min(total_entries),
                total_entries,
                visible_range: 0..0,
                first_viewport_idx: 0,
                top_spacer_px: None,
                bottom_spacer_px: None,
                header_offset_px,
            };
        }

        let eff_vp_h = if viewport_height_px.is_finite() && viewport_height_px > 1.0 {
            viewport_height_px as f64
        } else {
            DEFAULT_VIEWPORT_HEIGHT_PX as f64
        };
        let overscan = overscan_px.max(0.0) as f64;
        let total_h = self.total_height_f64(window_start, total_entries);
        let max_list_scroll = (total_h - eff_vp_h).max(0.0);

        let list_scroll_top = match anchor {
            ViewportAnchor::Top => 0.0,
            ViewportAnchor::Tail => max_list_scroll,
            ViewportAnchor::Offset => {
                let raw_top = if scroll_offset_y.is_finite() {
                    (-scroll_offset_y).max(0.0) as f64
                } else {
                    0.0
                };
                (raw_top - header_offset_px.max(0.0) as f64).clamp(0.0, max_list_scroll)
            }
        };

        let first_viewport_idx = self.entry_at_y(window_start, total_entries, list_scroll_top);
        let top_bound = (list_scroll_top - overscan).max(0.0);
        let bottom_bound = list_scroll_top + eff_vp_h + overscan;

        let vis_start = self.entry_at_y(window_start, total_entries, top_bound);
        let vis_end = if bottom_bound >= total_h {
            total_entries
        } else {
            (self.entry_at_y(window_start, total_entries, bottom_bound) + 1)
                .max(vis_start + 1)
                .min(total_entries)
        };

        let gap = self.gap_px as f64;
        let top_spacer_px = if vis_start > window_start {
            Some((self.row_top_f64(window_start, vis_start) - gap).max(0.0) as f32)
        } else {
            None
        };
        let bottom_spacer_px = if vis_end < total_entries {
            let end_top = self.row_top_f64(window_start, total_entries);
            let vis_end_top = self.row_top_f64(window_start, vis_end);
            Some((end_top - vis_end_top - gap).max(0.0) as f32)
        } else {
            None
        };

        VirtualTranscriptPlan {
            window_start,
            total_entries,
            visible_range: vis_start..vis_end,
            first_viewport_idx,
            top_spacer_px,
            bottom_spacer_px,
            header_offset_px,
        }
    }
}

/// Computes the vertical scroll-anchor delta (px) needed to keep visible content stationary
/// when a newly-measured row strictly above `first_viewport_idx` changes height.
/// Returns `0.0` when auto-following the bottom, during pointer drag, during programmatic
/// scroll animation, or when the changed row is inside/below the viewport.
pub fn scroll_anchor_delta_for_measurement(
    entry_idx: usize,
    first_viewport_idx: usize,
    record: HeightRecordResult,
    auto_follow_enabled: bool,
    user_pointer_down: bool,
    scroll_anim_in_flight: bool,
) -> f32 {
    if auto_follow_enabled || user_pointer_down || scroll_anim_in_flight {
        return 0.0;
    }
    let mut delta = 0.0f32;
    if entry_idx < first_viewport_idx {
        delta += record.delta_px;
    }
    if let Some((evicted_idx, evicted_delta)) = record.evicted
        && evicted_idx < first_viewport_idx
    {
        delta += evicted_delta;
    }
    delta
}

/// Finds the latest `FlightEntry::Prompt` index in `[window_start, search_end]` without
/// allocating or scanning entries beyond the first match.
pub fn find_earlier_prompt_index(
    entries: &[FlightEntry],
    window_start: usize,
    search_end: usize,
) -> Option<usize> {
    if entries.is_empty() || window_start >= entries.len() || search_end < window_start {
        return None;
    }
    let end = search_end.min(entries.len() - 1);
    entries[window_start..=end]
        .iter()
        .rposition(|e| matches!(e, FlightEntry::Prompt { .. }))
        .map(|rel| window_start + rel)
}

/// Hover preview for a rail tick: the prompt (one line) and the start of the reply to it.
pub fn rail_preview(entries: &[FlightEntry], prompt_idx: usize) -> (String, String) {
    fn clip(s: &str, max: usize) -> String {
        let flat = s.split_whitespace().collect::<Vec<_>>().join(" ");
        if flat.chars().count() > max {
            format!("{}…", flat.chars().take(max - 1).collect::<String>().trim_end())
        } else {
            flat
        }
    }
    let title = match entries.get(prompt_idx) {
        Some(FlightEntry::Prompt { text, .. }) => clip(text, 80),
        _ => String::new(),
    };
    let reply = entries
        .iter()
        .skip(prompt_idx + 1)
        .take_while(|e| !matches!(e, FlightEntry::Prompt { .. }))
        .filter_map(|e| match e {
            FlightEntry::AgentTurn { body, .. } if !body.trim().is_empty() => Some(body.as_str()),
            _ => None,
        })
        .last()
        .map(|b| clip(b, 170))
        .unwrap_or_default();
    (title, reply)
}

pub fn find_later_prompt_index(entries: &[FlightEntry], from: usize) -> Option<usize> {
    entries
        .iter()
        .enumerate()
        .skip(from)
        .find(|(_, e)| matches!(e, FlightEntry::Prompt { .. }))
        .map(|(i, _)| i)
}

/// Computes the GPUI scroll `offset_y` (`<= 0.0`) to jump up to the previous user `Prompt`
/// inside `[window_start, entries.len())`, using an optional `(entries_len, window_start,
/// search_end, found_idx)` memoization slot so even prompt-less 100k threads stay `O(1)`
/// per frame. Works identically for mounted and unmounted (virtualized) prompts without
/// allocating a `Vec<f32>`.
#[allow(clippy::too_many_arguments)]
pub fn find_earlier_prompt_scroll_y_cached(
    entries: &[FlightEntry],
    window_start: usize,
    height_index: &mut TranscriptHeightIndex,
    earlier_prompt_cache: &mut Option<(usize, usize, usize, Option<usize>)>,
    header_offset_px: f32,
    current_offset_y: f32,
    max_offset_y: f32,
) -> Option<f32> {
    let safe_max = if max_offset_y.is_finite() && max_offset_y > 0.0 {
        max_offset_y
    } else {
        0.0
    };
    if safe_max <= 1.0 || window_start >= entries.len() {
        return None;
    }
    let viewport_top = clamp_non_negative(-current_offset_y, safe_max);
    let threshold = viewport_top - 8.0;
    if threshold <= 0.0 {
        return None;
    }

    let search_y = ((threshold + NAV_TOP_PADDING_PX) as f64 - header_offset_px.max(0.0) as f64)
        .max(0.0);
    let mut cursor = height_index.entry_at_y(window_start, entries.len(), search_y);
    loop {
        let prompt_idx = if let Some((clen, cws, ccur, cfound)) = *earlier_prompt_cache
            && clen == entries.len()
            && cws == window_start
            && ccur == cursor
        {
            cfound
        } else {
            let found = find_earlier_prompt_index(entries, window_start, cursor);
            *earlier_prompt_cache = Some((entries.len(), window_start, cursor, found));
            found
        };
        let Some(prompt_idx) = prompt_idx else {
            return None;
        };
        let top_y =
            header_offset_px + height_index.row_top_f64(window_start, prompt_idx) as f32;
        if top_y.is_finite() {
            let landing_top = if prompt_idx == window_start && top_y <= NAV_TOP_PADDING_PX + 12.0 {
                0.0
            } else {
                (top_y - NAV_TOP_PADDING_PX).max(0.0)
            };
            if landing_top < threshold {
                return Some(-clamp_non_negative(landing_top, safe_max));
            }
        }
        if prompt_idx == window_start {
            return None;
        }
        cursor = prompt_idx - 1;
    }
}

/// Computes the GPUI scroll `offset_y` (`<= 0.0`) to jump up to the previous user `Prompt`
/// inside `[window_start, entries.len())`, working identically for mounted and unmounted
/// (virtualized) prompts without allocating a `Vec<f32>`.
#[cfg_attr(not(test), allow(dead_code))]
pub fn find_earlier_prompt_scroll_y(
    entries: &[FlightEntry],
    window_start: usize,
    height_index: &mut TranscriptHeightIndex,
    header_offset_px: f32,
    current_offset_y: f32,
    max_offset_y: f32,
) -> Option<f32> {
    let mut cache = None;
    find_earlier_prompt_scroll_y_cached(
        entries,
        window_start,
        height_index,
        &mut cache,
        header_offset_px,
        current_offset_y,
        max_offset_y,
    )
}

// ---------------------------------------------------------------------------
// Bounded & incremental markdown segment refresh + fast code-block slicing
// ---------------------------------------------------------------------------

/// Attempts an `O(|delta|)` in-place append to the final `MarkdownSegment` (`Prose` or open
/// `CodeBlock`) when a streaming turn grew monotonically without introducing code fences.
fn try_incremental_prose_append(
    body: &str,
    prev_len: usize,
    parsed_segments: &mut [MarkdownSegment],
) -> bool {
    if prev_len == 0 || prev_len >= body.len() || !body.is_char_boundary(prev_len) {
        return false;
    }
    let prev = &body[..prev_len];
    let delta = &body[prev_len..];
    if delta.contains('\r') {
        return false;
    }
    // Inspect from the start of the line containing `prev_len` so fences split across chunks
    // (e.g. `` `` `` + `` ` `` or inline ```mu_delegate) safely fall back to full parsing.
    let line_start = prev.rfind('\n').map_or(0, |i| i + 1);
    if body[line_start..].contains("```") {
        return false;
    }
    match parsed_segments.last_mut() {
        Some(MarkdownSegment::Prose(last_prose)) => {
            // `split_markdown_code_blocks` trims trailing whitespace from the final prose segment.
            // Re-attach any whitespace that had been trimmed off `prev` only once non-whitespace
            // arrives in `delta`, preserving exact byte-for-byte parity with a full split.
            let delta_trimmed = delta.trim_end();
            if delta_trimmed.is_empty() {
                return true;
            }
            let prev_trimmed_len = prev.trim_end().len();
            if prev_trimmed_len < prev.len() {
                let tail_ws = &prev[prev_trimmed_len..];
                if tail_ws.contains('\r') {
                    return false;
                }
                last_prose.push_str(tail_ws);
            }
            last_prose.push_str(delta_trimmed);
            true
        }
        Some(MarkdownSegment::CodeBlock { code, .. }) => {
            // Only safe when the code block is still open (no closing fence at end of `prev`)
            // and `prev` did not end on a fence header line without a newline.
            let prev_trimmed_end = prev.trim_end();
            let prev_last_line = prev_trimmed_end
                .rfind('\n')
                .map_or(prev_trimmed_end, |i| &prev_trimmed_end[i + 1..])
                .trim();
            if prev_last_line.starts_with("```") {
                return false;
            }
            // Match `str::lines()` + `join("\n")`: ignore a single trailing `\n` on `delta`
            // until a subsequent character follows it.
            let prev_had_nl = prev.ends_with('\n');
            let delta_no_trail_nl = delta.strip_suffix('\n').unwrap_or(delta);
            if delta_no_trail_nl.is_empty() {
                return true;
            }
            if prev_had_nl && !code.is_empty() {
                code.push('\n');
            }
            code.push_str(delta_no_trail_nl);
            true
        }
        None => false,
    }
}

/// Refreshes stale `parsed_segments` ONLY for `AgentTurn` entries inside `range`, leaving
/// offscreen entries untouched. Returns the number of entries actually updated.
pub fn refresh_markdown_segments_in_range(
    entries: &mut [FlightEntry],
    range: Range<usize>,
) -> usize {
    let start = range.start.min(entries.len());
    let end = range.end.min(entries.len());
    if start >= end {
        return 0;
    }
    let mut updated = 0usize;
    for entry in &mut entries[start..end] {
        if let FlightEntry::AgentTurn {
            body,
            parsed_segments,
            parsed_body_len,
            ..
        } = entry
            && *parsed_body_len != body.len()
        {
            if body.is_empty() {
                parsed_segments.clear();
            } else if !try_incremental_prose_append(body, *parsed_body_len, parsed_segments) {
                *parsed_segments = split_markdown_code_blocks(body);
            }
            *parsed_body_len = body.len();
            updated += 1;
        }
    }
    updated
}

/// Fast byte-level line count matching `code.lines().count()` exactly without allocating.
pub fn count_code_lines(code: &str) -> usize {
    if code.is_empty() {
        return 0;
    }
    let bytes = code.as_bytes();
    let newlines = bytes.iter().filter(|&&b| b == b'\n').count();
    if bytes.last() == Some(&b'\n') {
        newlines
    } else {
        newlines + 1
    }
}

/// Zero-allocation prefix slice containing at most `max_lines` lines (matching
/// `code.lines().take(max_lines)`), so collapsed code blocks tokenize only their preview.
pub fn slice_first_n_lines(code: &str, max_lines: usize) -> &str {
    if max_lines == 0 || code.is_empty() {
        return "";
    }
    let mut lines_seen = 0usize;
    for (i, &b) in code.as_bytes().iter().enumerate() {
        if b == b'\n' {
            lines_seen += 1;
            if lines_seen == max_lines {
                return &code[..=i];
            }
        }
    }
    code
}

#[cfg(test)]
mod tests {
    use chrono::Local;

    use super::*;
    use crate::model::{AgentRoleKind, EffortLevel, ModelSpec, TokenUsage, ToolCallEntry};

    fn make_prompt(text: &str) -> FlightEntry {
        FlightEntry::Prompt {
            id: String::new(),
            text: text.to_string(),
            timestamp: Local::now(),
            checkpoint: None,
            badge: None,
        }
    }

    #[test]
    fn rail_preview_shows_the_prompt_and_the_last_reply_of_its_exchange() {
        let entries = vec![
            make_prompt("Is   that\nit?"),
            make_agent_turn("a", "Worker", "worker notes", Vec::new(), false),
            make_agent_turn("b", "Lead", &"word ".repeat(80), Vec::new(), false),
            make_prompt("next"),
            make_agent_turn("c", "Lead", "next reply", Vec::new(), false),
        ];
        let (title, reply) = rail_preview(&entries, 0);
        assert_eq!(title, "Is that it?");
        assert!(reply.starts_with("word word") && reply.ends_with('…'));
        assert!(reply.chars().count() <= 170);
        assert_eq!(rail_preview(&entries, 3), ("next".into(), "next reply".into()));
        assert_eq!(rail_preview(&[make_prompt("solo")], 0), ("solo".into(), String::new()));
        assert_eq!(find_later_prompt_index(&entries, 1), Some(3));
        assert_eq!(find_later_prompt_index(&entries, 4), None);
    }

    fn make_tool(id: &str, verb: &str, target: &str) -> ToolCallEntry {
        ToolCallEntry {
            id: id.to_string(),
            verb: verb.to_string(),
            target: target.to_string(),
            added: 0,
            removed: 0,
            lines: Vec::new(),
            expanded: false,
        }
    }

    fn make_agent_turn(
        id: &str,
        role: &str,
        body: &str,
        tools: Vec<ToolCallEntry>,
        streaming: bool,
    ) -> FlightEntry {
        FlightEntry::AgentTurn {
            id: id.to_string(),
            role: role.to_string(),
            kind: AgentRoleKind::Lead,
            model: ModelSpec::opus_5_5(),
            effort: EffortLevel::Medium,
            ultracode: false,
            worker_badge: None,
            body: body.to_string(),
            duration_label: "1.2s".to_string(),
            tokens: TokenUsage::default(),
            tokens_per_sec: None,
            tools,
            streaming,
            thinking: false,
            thinking_ms: 0,
            thinking_started_at: None,
            thought_text: String::new(),
            details_expanded: false,
            parsed_segments: Vec::new(),
            parsed_body_len: 0,
        }
    }

    fn make_approval(id: &str, title: &str, command: &str) -> ApprovalRequest {
        ApprovalRequest {
            id: id.to_string(),
            title: title.to_string(),
            command: command.to_string(),
            dangerous: false,
            origin: String::new(),
        }
    }

    #[test]
    fn fold_eligibility_protects_newest_streaming_and_pending_approval_turns() {
        let entries = vec![
            make_prompt("First prompt"),
            make_agent_turn("t1", "Lead", "First reply", vec![], false),
            make_agent_turn("t2", "Worker", "Streaming reply", vec![], true),
            FlightEntry::SystemNote {
                text: "Note".into(),
                is_error: false,
            },
            make_agent_turn("t3", "Lead", "Newest reply", vec![], false),
            FlightEntry::SystemNote {
                text: "Trailing note".into(),
                is_error: false,
            },
        ];

        // Index 0 (older prompt) and index 1 (older finished agent turn) are foldable
        assert!(is_turn_foldable(&entries, 0, None));
        assert!(is_turn_foldable(&entries, 1, None));
        // Index 2 is streaming -> never foldable
        assert!(!is_turn_foldable(&entries, 2, None));
        // Index 3 & 5 are SystemNotes -> never foldable
        assert!(!is_turn_foldable(&entries, 3, None));
        assert!(!is_turn_foldable(&entries, 5, None));
        // Index 4 is newest turn (ignoring trailing SystemNote) -> never foldable
        assert!(!is_turn_foldable(&entries, 4, None));
        // Index 1 holding a pending approval -> never foldable
        assert!(!is_turn_foldable(&entries, 1, Some(1)));
        // Out of bounds -> false
        assert!(!is_turn_foldable(&entries, 99, None));
    }

    #[test]
    fn fold_toggle_and_revert_clear_preserve_surviving_entries_only() {
        let entries = vec![
            make_prompt("Turn 0"),
            make_agent_turn("t1", "Lead", "Turn 1", vec![], false),
            make_prompt("Turn 2"),
            make_agent_turn("t3", "Lead", "Turn 3", vec![], false),
        ];
        let mut folded = HashSet::new();

        assert!(toggle_turn_folded(&mut folded, "sess-a-1", &entries, 0, None));
        assert!(toggle_turn_folded(&mut folded, "sess-a-1", &entries, 1, None));
        assert!(toggle_turn_folded(&mut folded, "sess-a-1", &entries, 2, None));
        // Newest turn cannot be folded
        assert!(!toggle_turn_folded(&mut folded, "sess-a-1", &entries, 3, None));
        // Other session fold state
        assert!(toggle_turn_folded(&mut folded, "sess-b-2", &entries, 2, None));

        // If a previously folded turn hosts an approval, clearing its fold entry keeps it
        // expanded after the approval resolves until the user explicitly folds it again.
        assert!(!is_turn_effectively_folded(&folded, "sess-a-1", &entries, 1, Some(1)));
        assert!(clear_fold_for_approval_host(&mut folded, "sess-a-1", Some(1)));
        assert!(!is_turn_effectively_folded(&folded, "sess-a-1", &entries, 1, None));
        // User can manually fold it again afterward
        assert!(toggle_turn_folded(&mut folded, "sess-a-1", &entries, 1, None));
        assert!(is_turn_effectively_folded(&folded, "sess-a-1", &entries, 1, None));

        // New message arrives -> previous fold state survives on indices 0, 1, 2
        let mut extended = entries.clone();
        extended.push(make_prompt("Turn 4"));
        assert!(is_turn_effectively_folded(&folded, "sess-a-1", &extended, 0, None));
        assert!(is_turn_effectively_folded(&folded, "sess-a-1", &extended, 2, None));

        // Revert to checkpoint at entry_idx = 2 clears >= 2 for sess-a-1 only
        clear_turn_fold_state_from(&mut folded, "sess-a-1", 2);
        assert!(folded.contains(&turn_fold_key("sess-a-1", 0)));
        assert!(folded.contains(&turn_fold_key("sess-a-1", 1)));
        assert!(!folded.contains(&turn_fold_key("sess-a-1", 2)));
        assert!(folded.contains(&turn_fold_key("sess-b-2", 2)));

        // Unfolding turn 0 works cleanly
        assert!(!toggle_turn_folded(&mut folded, "sess-a-1", &entries, 0, None));
        assert!(!folded.contains(&turn_fold_key("sess-a-1", 0)));
    }

    #[test]
    fn fold_summary_formats_role_first_line_and_tool_count() {
        let prompt = make_prompt("\n  Fix the webhook retry backoff\nSecond line details");
        let ps = summarize_turn_for_fold(&prompt).expect("prompt summary");
        assert_eq!(ps.role, "You");
        assert_eq!(ps.first_line, "Fix the webhook retry backoff");
        assert_eq!(ps.tool_count, 0);
        assert_eq!(ps.one_line(), "You · Fix the webhook retry backoff");

        let agent = make_agent_turn(
            "t1",
            "Lead",
            "## Updated retry policy\nMore details here",
            vec![
                make_tool("c1", "Read", "src/retry.rs"),
                make_tool("c2", "Edit", "src/retry.rs"),
            ],
            false,
        );
        let as_sum = summarize_turn_for_fold(&agent).expect("agent summary");
        assert_eq!(as_sum.role, "Lead");
        assert_eq!(as_sum.first_line, "Updated retry policy");
        assert_eq!(as_sum.tool_count, 2);
        assert_eq!(as_sum.one_line(), "Lead · Updated retry policy · 2 tools");

        let tool_only = make_agent_turn(
            "t2",
            "Worker",
            "   ",
            vec![make_tool("c3", "Run", "cargo test --offline")],
            false,
        );
        let ts = summarize_turn_for_fold(&tool_only).expect("tool-only summary");
        assert_eq!(ts.first_line, "Run cargo test --offline");
        assert_eq!(ts.tool_count, 1);
        assert_eq!(ts.one_line(), "Worker · Run cargo test --offline · 1 tool");

        assert!(summarize_turn_for_fold(&FlightEntry::SystemNote {
            text: "ok".into(),
            is_error: false,
        })
        .is_none());
    }

    #[test]
    fn approval_host_turn_restricts_to_newest_turn_and_never_attaches_to_older_turn() {
        let entries = vec![
            make_prompt("Run tests"),
            make_agent_turn(
                "t1",
                "Lead",
                "Checking",
                vec![make_tool("tool-old", "Run", "cargo test")],
                false,
            ),
            make_agent_turn(
                "t2",
                "Worker",
                "Running targeted test",
                vec![make_tool("tool-42", "Run", "cargo test webhook_retry --offline")],
                true,
            ),
            FlightEntry::SystemNote {
                text: "info".into(),
                is_error: false,
            },
        ];

        // Exact tool.id match in the newest turn (ignoring trailing SystemNote)
        let req_by_id = make_approval("tool-42", "Run command", "something else");
        assert_eq!(find_approval_host_turn(&entries, &req_by_id), Some(2));

        // Command text match in the newest turn (e.g. Gemini fresh UUID id)
        let req_by_cmd = make_approval("uuid-999", "Run command", "cargo test webhook_retry");
        assert_eq!(find_approval_host_turn(&entries, &req_by_cmd), Some(2));

        // Exact id or matching command ONLY in an older turn -> None (never attach to older turn)
        let req_earlier_id = make_approval("tool-old", "Run command", "different");
        assert_eq!(find_approval_host_turn(&entries, &req_earlier_id), None);

        let entries_newest_no_tools = vec![
            make_prompt("Run tests"),
            make_agent_turn(
                "t1",
                "Lead",
                "Checking",
                vec![make_tool("tool-old", "Run", "cargo test")],
                false,
            ),
            make_agent_turn("t2", "Worker", "Starting...", vec![], true),
        ];
        // Newest turn's tool call not upserted yet, older turn ran the same command -> None
        let req_same_cmd = make_approval("uuid-fresh", "Run command", "cargo test");
        assert_eq!(
            find_approval_host_turn(&entries_newest_no_tools, &req_same_cmd),
            None
        );

        // Newest turn is a user Prompt after an older matching AgentTurn -> None
        let entries_prompt_newest = vec![
            make_agent_turn(
                "t1",
                "Lead",
                "Checking",
                vec![make_tool("tool-old", "Run", "cargo test")],
                false,
            ),
            make_prompt("Run cargo test again"),
        ];
        assert_eq!(
            find_approval_host_turn(&entries_prompt_newest, &req_same_cmd),
            None
        );

        // Requesting tool call cannot be found -> None (card goes at end of transcript)
        let req_missing = make_approval("uuid-missing", "Delete file", "rm -rf /tmp/scratch");
        assert_eq!(find_approval_host_turn(&entries, &req_missing), None);

        // Empty transcript -> None (end of transcript)
        assert_eq!(find_approval_host_turn(&[], &req_by_id), None);
    }

    #[test]
    fn approval_sticky_notice_requires_full_button_row_visibility_and_measured_bounds() {
        // 1. Header-only overlap: card spans 550..710, button row spans 670..700, viewport 600,
        //    offset 0 -> only header (550..600) is in view, buttons are off screen -> NOT visible.
        assert!(!is_approval_card_visible(670.0, 700.0, 0.0, 600.0));
        assert!(should_show_approval_sticky_notice(
            true,
            Some((670.0, 700.0)),
            0.0,
            600.0,
        ));

        // 2. Buttons fully in view: card spans 900..1060, button row spans 1015..1045, viewport 600,
        //    offset -600 -> buttons screen Y is 415..445 -> visible -> hide sticky notice.
        assert!(is_approval_card_visible(1015.0, 1045.0, -600.0, 600.0));
        assert!(!should_show_approval_sticky_notice(
            true,
            Some((1015.0, 1045.0)),
            -600.0,
            600.0,
        ));

        // 3. Card taller than the viewport with buttons in view: card spans 200..1100 (900px > 600px),
        //    button row spans 1040..1075, offset -500 -> buttons screen Y is 540..575 -> visible.
        assert!(is_approval_card_visible(1040.0, 1075.0, -500.0, 600.0));
        assert!(!should_show_approval_sticky_notice(
            true,
            Some((1040.0, 1075.0)),
            -500.0,
            600.0,
        ));

        // 4. Buttons half clipped at the bottom edge: button row spans 584..616, viewport 600,
        //    offset 0 -> bottom half extends past 600 -> NOT visible -> show sticky notice.
        assert!(!is_approval_card_visible(584.0, 616.0, 0.0, 600.0));
        assert!(should_show_approval_sticky_notice(
            true,
            Some((584.0, 616.0)),
            0.0,
            600.0,
        ));

        // 5. Buttons half clipped at the top edge -> NOT visible.
        assert!(!is_approval_card_visible(590.0, 622.0, -605.0, 600.0));
        assert!(should_show_approval_sticky_notice(
            true,
            Some((590.0, 622.0)),
            -605.0,
            600.0,
        ));

        // 6. Before first paint (unmeasured bounds): treat as NOT visible -> show sticky notice.
        assert!(should_show_approval_sticky_notice(true, None, -600.0, 600.0));

        // 7. No pending approval -> never show notice.
        assert!(!should_show_approval_sticky_notice(
            false,
            Some((670.0, 700.0)),
            0.0,
            600.0,
        ));
        assert!(!should_show_approval_sticky_notice(false, None, 0.0, 600.0));
    }

    #[test]
    fn approval_arming_delay_ignores_clicks_until_350ms_elapsed() {
        let t0 = Instant::now();

        // No recorded timestamp yet -> not armed
        assert!(!is_approval_armed(None, t0));
        assert_eq!(
            approval_arm_remaining(None, t0),
            Duration::from_millis(APPROVAL_ARM_DELAY_MS)
        );

        // Immediately at first render / scroll move -> not armed
        assert!(!is_approval_armed(Some(t0), t0));
        // Just before 350ms -> still not armed
        assert!(!is_approval_armed(
            Some(t0),
            t0 + Duration::from_millis(APPROVAL_ARM_DELAY_MS - 1)
        ));
        assert_eq!(
            approval_arm_remaining(
                Some(t0),
                t0 + Duration::from_millis(APPROVAL_ARM_DELAY_MS - 1)
            ),
            Duration::from_millis(1)
        );
        // Exactly at 350ms -> armed
        assert!(is_approval_armed(
            Some(t0),
            t0 + Duration::from_millis(APPROVAL_ARM_DELAY_MS)
        ));
        assert_eq!(
            approval_arm_remaining(Some(t0), t0 + Duration::from_millis(APPROVAL_ARM_DELAY_MS)),
            Duration::ZERO
        );
        // After programmatic scroll re-arms at t1 -> disarmed again until t1 + 350ms
        let t1 = t0 + Duration::from_millis(500);
        assert!(!is_approval_armed(Some(t1), t1 + Duration::from_millis(200)));
        assert!(is_approval_armed(
            Some(t1),
            t1 + Duration::from_millis(APPROVAL_ARM_DELAY_MS)
        ));
    }

    #[test]
    fn navigation_targets_select_earlier_prompts_decision_card_and_latest() {
        let tops = [24.0, 500.0, 1200.0];
        let max_y = 1800.0;

        // Walking up from bottom visits prompt 2 -> prompt 1 -> prompt 0 (snaps to 0.0) -> None
        let s1 = select_earlier_user_message_scroll_y(&tops, -1800.0, max_y).unwrap();
        assert!((s1 - (-1180.0)).abs() < 0.01);

        let s2 = select_earlier_user_message_scroll_y(&tops, s1, max_y).unwrap();
        assert!((s2 - (-480.0)).abs() < 0.01);

        let s3 = select_earlier_user_message_scroll_y(&tops, s2, max_y).unwrap();
        assert!((s3 - 0.0).abs() < 0.01);

        assert_eq!(select_earlier_user_message_scroll_y(&tops, s3, max_y), None);

        // Unscrollable transcript has no earlier target
        assert_eq!(select_earlier_user_message_scroll_y(&tops, 0.0, 0.0), None);

        // Decision card centering: card at 800..960 in 600px viewport -> center 880 - 300 = 580
        let dec_mid =
            compute_target_scroll_y_for_card(800.0, 960.0, Some((920.0, 950.0)), 600.0, 1500.0);
        assert!((dec_mid - (-580.0)).abs() < 0.01);

        // Decision card near bottom clamps to -max_offset_y
        let dec_bot =
            compute_target_scroll_y_for_card(1900.0, 2060.0, Some((2020.0, 2050.0)), 600.0, 1500.0);
        assert!((dec_bot - (-1500.0)).abs() < 0.01);

        // Decision pill shows only while an approval is pending AND its button row is not fully visible
        assert!(show_decision_nav_button(
            true,
            Some((900.0, 936.0)),
            -100.0,
            600.0
        ));
        assert!(!show_decision_nav_button(
            true,
            Some((400.0, 436.0)),
            -100.0,
            600.0
        ));
        assert!(!show_decision_nav_button(false, None, 0.0, 600.0));

        // Latest pill hides within 28px of bottom and appears once scrolled > 28px up
        // (even while still inside the 56px auto-follow tolerance).
        assert!(!show_latest_nav_button(true, -480.0, 500.0));
        assert!(!show_latest_nav_button(true, -472.0, 500.0));
        assert!(show_latest_nav_button(true, -460.0, 500.0));
        assert!(show_latest_nav_button(true, -120.0, 500.0));
        assert!(!show_latest_nav_button(false, -120.0, 500.0));
    }

    #[test]
    fn streaming_auto_follow_survives_scroll_animation_and_suspends_during_drag() {
        // Mid-animation of "Latest" (or "Decision" near bottom): still far from bottom,
        // streaming output must NOT turn auto_follow_enabled off and must NOT queue a snap.
        assert_eq!(
            decide_streaming_auto_follow(true, true, false, -100.0, 1000.0),
            StreamingFollowUpdate {
                auto_follow_enabled: true,
                queue_follow_scroll: false,
            }
        );

        // Once the Latest animation completes at the bottom, streaming output queues follow.
        assert_eq!(
            decide_streaming_auto_follow(true, false, false, -1000.0, 1000.0),
            StreamingFollowUpdate {
                auto_follow_enabled: true,
                queue_follow_scroll: true,
            }
        );

        // During an "Earlier" animation (auto_follow_enabled == false), follow stays off.
        assert_eq!(
            decide_streaming_auto_follow(false, true, false, -980.0, 1000.0),
            StreamingFollowUpdate {
                auto_follow_enabled: false,
                queue_follow_scroll: false,
            }
        );

        // While dragging the scrollbar thumb within 56px of the bottom, auto-follow is suspended
        // and does not snap the viewport back.
        assert_eq!(
            decide_streaming_auto_follow(true, false, true, -960.0, 1000.0),
            StreamingFollowUpdate {
                auto_follow_enabled: true,
                queue_follow_scroll: false,
            }
        );

        // On pointer release, follow is decided from the resting scroll position.
        assert!(next_auto_follow_after_pointer_release(-960.0, 1000.0));
        assert!(!next_auto_follow_after_pointer_release(-700.0, 1000.0));

        // Idle and scrolled away from bottom disables auto-follow.
        assert_eq!(
            decide_streaming_auto_follow(true, false, false, -200.0, 1000.0),
            StreamingFollowUpdate {
                auto_follow_enabled: false,
                queue_follow_scroll: false,
            }
        );
    }

    #[test]
    fn auto_follow_and_motion_helpers_behave_accurately() {
        // Near bottom follows when enabled
        assert!(should_auto_follow(true, -480.0, 500.0));
        // Scrolled away stops following
        assert!(!should_auto_follow(true, -200.0, 500.0));
        // Explicitly disabled stops following even at bottom
        assert!(!should_auto_follow(false, -500.0, 500.0));

        // Upward wheel scroll stops auto-follow immediately even if still within bottom threshold
        assert!(!next_auto_follow_after_scroll(-490.0, 500.0, 12.0));
        // Downward scroll back near bottom resumes auto-follow
        assert!(next_auto_follow_after_scroll(-480.0, 500.0, -24.0));
        // Downward scroll still far from bottom stays paused
        assert!(!next_auto_follow_after_scroll(-200.0, 500.0, -24.0));

        // Motion settings
        assert!(should_animate_scroll(false, false));
        assert!(!should_animate_scroll(true, false));
        assert!(!should_animate_scroll(false, true));
        assert!(!should_animate_scroll(true, true));

        // Cubic ease-out interpolation
        assert!((interpolate_scroll_y(0.0, -400.0, 0.0) - 0.0).abs() < 1e-4);
        assert!((interpolate_scroll_y(0.0, -400.0, 1.0) - (-400.0)).abs() < 1e-4);
        assert!(interpolate_scroll_y(0.0, -400.0, 0.5) < -300.0);
    }

    #[test]
    fn approval_bounds_change_triggers_rearm_beyond_half_pixel() {
        let base = WindowRect {
            x: 120.0,
            y: 420.0,
            width: 340.0,
            height: 32.0,
        };
        // First measurement records bounds without triggering a re-arm loop.
        assert!(!approval_bounds_changed(None, base));
        // Identical or sub-0.5px jitter does not re-arm.
        assert!(!approval_bounds_changed(Some(base), base));
        assert!(!approval_bounds_changed(
            Some(base),
            WindowRect {
                x: base.x + 0.5,
                y: base.y - 0.5,
                width: base.width + 0.4,
                height: base.height - 0.4,
            }
        ));
        // Moving origin or changing size by > 0.5px triggers re-arm.
        assert!(approval_bounds_changed(
            Some(base),
            WindowRect { y: base.y + 0.6, ..base }
        ));
        assert!(approval_bounds_changed(
            Some(base),
            WindowRect { x: base.x - 1.0, ..base }
        ));
        assert!(approval_bounds_changed(
            Some(base),
            WindowRect { width: base.width + 2.0, ..base }
        ));
        assert!(approval_bounds_changed(
            Some(base),
            WindowRect { height: base.height + 1.0, ..base }
        ));
    }

    #[test]
    fn approval_click_requires_press_and_release_on_same_armed_button() {
        // Mouse-down while disarmed records nothing.
        assert_eq!(
            record_approval_mouse_down("s1", "req-1", ApprovalButton::Approve, false),
            None
        );
        // Mouse-down while armed records the exact button and request.
        let pressed = record_approval_mouse_down("s1", "req-1", ApprovalButton::Deny, true)
            .expect("armed press");

        // Releasing on the same armed button resolves.
        assert!(should_resolve_approval_mouse_up(
            Some(&pressed),
            "s1",
            "req-1",
            ApprovalButton::Deny,
            true
        ));
        // Pressing one button and releasing on another does NOT resolve.
        assert!(!should_resolve_approval_mouse_up(
            Some(&pressed),
            "s1",
            "req-1",
            ApprovalButton::ApproveAndBypass,
            true
        ));
        // Different request id or session does NOT resolve.
        assert!(!should_resolve_approval_mouse_up(
            Some(&pressed),
            "s1",
            "req-2",
            ApprovalButton::Deny,
            true
        ));
        assert!(!should_resolve_approval_mouse_up(
            Some(&pressed),
            "s2",
            "req-1",
            ApprovalButton::Deny,
            true
        ));
        // Disarmed at mouse-up or cleared press record does NOT resolve.
        assert!(!should_resolve_approval_mouse_up(
            Some(&pressed),
            "s1",
            "req-1",
            ApprovalButton::Deny,
            false
        ));
        assert!(!should_resolve_approval_mouse_up(
            None,
            "s1",
            "req-1",
            ApprovalButton::Deny,
            true
        ));
    }

    #[test]
    fn reconcile_approval_arm_entries_prunes_stale_and_unmounted_cards() {
        let t0 = Instant::now();
        let mut armed = HashMap::from([
            (("s1".to_string(), "req-1".to_string()), t0),
            (("s1".to_string(), "req-old".to_string()), t0),
            (("s2".to_string(), "req-other".to_string()), t0),
        ]);

        // Active card rendered in previous frame: keep ONLY (s1, req-1), prune all others.
        assert!(reconcile_approval_arm_entries(&mut armed, "s1", Some("req-1"), true));
        assert_eq!(armed.len(), 1);
        assert!(armed.contains_key(&("s1".to_string(), "req-1".to_string())));

        // Card was NOT rendered in previous frame (e.g. review open or session switch):
        // active entry is cleared so the reappearing card starts a fresh 350ms delay.
        assert!(!reconcile_approval_arm_entries(&mut armed, "s1", Some("req-1"), false));
        assert!(armed.is_empty());

        // Switching to a session with no pending approval clears every entry.
        armed.insert(("s1".to_string(), "req-1".to_string()), t0);
        assert!(!reconcile_approval_arm_entries(&mut armed, "s2", None, true));
        assert!(armed.is_empty());
    }

    #[test]
    fn tall_approval_card_targets_button_row_fully_in_view() {
        // Card spans 300..1000 (700px tall) in a 400px viewport; button row is at 950..986.
        let target_y = compute_target_scroll_y_for_card(
            300.0,
            1000.0,
            Some((950.0, 986.0)),
            400.0,
            1500.0,
        );
        assert!(is_approval_card_visible(950.0, 986.0, target_y, 400.0));
        assert!(!should_show_approval_sticky_notice(
            true,
            Some((950.0, 986.0)),
            target_y,
            400.0
        ));

        // Very short viewport (44px) barely larger than the 36px button row: still fully in view.
        let tight_y = compute_target_scroll_y_for_card(
            300.0,
            1000.0,
            Some((950.0, 986.0)),
            44.0,
            1500.0,
        );
        assert!(is_approval_card_visible(950.0, 986.0, tight_y, 44.0));

        // Fallback without measured button bounds still brings the card bottom into view.
        let fallback_y = compute_target_scroll_y_for_card(300.0, 1000.0, None, 400.0, 1500.0);
        assert!(is_approval_card_visible(950.0, 986.0, fallback_y, 400.0));
    }

    #[test]
    fn scroll_clamping_guards_nan_and_negative_max_without_panicking() {
        assert_eq!(clamp_non_negative(50.0, f32::NAN), 0.0);
        assert_eq!(clamp_non_negative(50.0, -10.0), 0.0);
        assert_eq!(clamp_non_negative(f32::NAN, 100.0), 0.0);
        assert_eq!(clamp_non_negative(150.0, 100.0), 100.0);

        let tops = [24.0, 500.0, 1200.0];
        assert_eq!(
            select_earlier_user_message_scroll_y(&tops, -300.0, f32::NAN),
            None
        );
        assert_eq!(
            select_earlier_user_message_scroll_y(&tops, -300.0, -5.0),
            None
        );
        assert_eq!(
            compute_target_scroll_y_for_card(200.0, 400.0, Some((350.0, 386.0)), 600.0, f32::NAN),
            0.0
        );
        assert_eq!(
            compute_target_scroll_y_for_card(200.0, 400.0, Some((350.0, 386.0)), 600.0, -10.0),
            0.0
        );
    }

    #[test]
    fn decision_nav_button_hides_when_button_row_is_fully_visible() {
        // One-line approval card sitting fully inside a 600px viewport at scroll_y = 0
        assert!(!show_decision_nav_button(
            true,
            Some((120.0, 152.0)),
            0.0,
            600.0
        ));
        // Still hidden when scrolled so the buttons sit cleanly inside [0, 600]
        assert!(!show_decision_nav_button(
            true,
            Some((720.0, 752.0)),
            -200.0,
            600.0
        ));
        // Shown when buttons are partially clipped at the bottom edge
        assert!(show_decision_nav_button(
            true,
            Some((780.0, 812.0)),
            -200.0,
            600.0
        ));
        // Shown before first paint measurement
        assert!(show_decision_nav_button(true, None, 0.0, 600.0));
        // Never shown without a pending approval
        assert!(!show_decision_nav_button(
            false,
            Some((900.0, 932.0)),
            0.0,
            600.0
        ));
    }

    #[test]
    fn approval_command_box_layout_caps_long_commands_and_keeps_short_ones_compact() {
        let one_line = approval_command_box_layout("cargo test --offline");
        assert_eq!(one_line.line_count, 1);
        assert!(!one_line.scrolls_vertically);
        assert_eq!(
            one_line.outer_height_px,
            APPROVAL_CMD_LINE_HEIGHT_PX + APPROVAL_CMD_VERTICAL_CHROME_PX
        );

        let eleven_lines = approval_command_box_layout(&(0..11).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n"));
        assert_eq!(eleven_lines.line_count, 11);
        assert!(!eleven_lines.scrolls_vertically);
        assert_eq!(eleven_lines.outer_height_px, 11.0 * 18.0 + 18.0);

        let twelve_lines = approval_command_box_layout(&(0..12).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n"));
        assert_eq!(twelve_lines.line_count, 12);
        assert!(twelve_lines.scrolls_vertically);
        assert_eq!(twelve_lines.outer_height_px, APPROVAL_CMD_MAX_HEIGHT_PX);

        let sixty_five_lines = approval_command_box_layout(
            &(0..65)
                .map(|i| format!("echo step {i}"))
                .collect::<Vec<_>>()
                .join("\r\n"),
        );
        assert_eq!(sixty_five_lines.line_count, 65);
        assert!(sixty_five_lines.scrolls_vertically);
        assert_eq!(sixty_five_lines.outer_height_px, APPROVAL_CMD_MAX_HEIGHT_PX);
        assert_eq!(
            split_approval_command_lines("a\r\nb\r\nc"),
            vec!["a", "b", "c"]
        );
    }

    fn linear_row_top(index: &TranscriptHeightIndex, window_start: usize, idx: usize) -> f64 {
        let mut y = 0.0f64;
        for i in window_start..idx {
            y += (index.height_of(i) + index.gap_px) as f64;
        }
        y
    }

    fn linear_entry_at_y(
        index: &TranscriptHeightIndex,
        window_start: usize,
        total_entries: usize,
        y_px: f64,
    ) -> usize {
        if window_start >= total_entries {
            return window_start.min(total_entries);
        }
        if y_px <= 0.0 {
            return window_start;
        }
        let mut y = 0.0f64;
        for i in window_start..total_entries {
            let next_y = y + (index.height_of(i) + index.gap_px) as f64;
            if next_y > y_px {
                return i;
            }
            y = next_y;
        }
        total_entries - 1
    }

    #[test]
    fn height_index_row_top_total_and_entry_at_y_match_linear_reference() {
        let mut idx = TranscriptHeightIndex::new(24.0, 120.0);
        // Mix of folded (32px), normal, and huge (4200px) rows across sparse positions.
        let overrides = [
            (0, 32.0),
            (3, 420.0),
            (4, 18.0),
            (10, 4200.0),
            (25, 64.0),
            (50, 950.0),
            (51, 32.0),
            (99, 310.0),
            (140, 180.0),
        ];
        for (i, h) in overrides {
            idx.record_measured_height(i, h, 50);
        }

        let total = 150;
        for window_start in [0usize, 3, 10, 26, 99] {
            for i in window_start..=total {
                let fast = idx.row_top_f64(window_start, i);
                let exact = linear_row_top(&idx, window_start, i);
                assert!(
                    (fast - exact).abs() < 1e-6,
                    "row_top mismatch ws={window_start} i={i}: fast={fast} exact={exact}"
                );
            }
            let total_h = idx.total_height_f64(window_start, total);
            let exact_total = (linear_row_top(&idx, window_start, total) - 24.0).max(0.0);
            assert!((total_h - exact_total).abs() < 1e-6);

            // Probe exact row boundaries, midpoints, gaps, and past-end values.
            for i in window_start..total {
                let top = linear_row_top(&idx, window_start, i);
                let h = idx.height_of(i) as f64;
                for probe in [
                    (top - 0.01).max(0.0),
                    top,
                    top + 0.01,
                    top + h * 0.5,
                    top + h + 12.0,
                    top + h + 23.99,
                ] {
                    let got = idx.entry_at_y(window_start, total, probe);
                    let want = linear_entry_at_y(&idx, window_start, total, probe);
                    assert_eq!(
                        got, want,
                        "entry_at_y mismatch ws={window_start} i={i} probe={probe}"
                    );
                }
            }
            assert_eq!(idx.entry_at_y(window_start, total, total_h + 5000.0), total - 1);
        }
    }

    #[test]
    fn viewport_plan_spacers_preserve_exact_total_height_across_all_positions() {
        let mut idx = TranscriptHeightIndex::new(24.0, 120.0);
        for i in (0..500).step_by(7) {
            idx.record_measured_height(i, 48.0 + ((i * 53) % 400) as f32, 250);
        }

        let window_start = 20;
        let total = 500;
        let expected_total = idx.total_height_f64(window_start, total);

        let probes = [
            (0.0f32, ViewportAnchor::Top),
            (0.0f32, ViewportAnchor::Tail),
            (-100.0, ViewportAnchor::Offset),
            (-12_000.0, ViewportAnchor::Offset),
            (-35_000.0, ViewportAnchor::Offset),
            (-(expected_total as f32), ViewportAnchor::Offset),
        ];

        for (offset_y, anchor) in probes {
            let plan = idx.plan_viewport(
                window_start,
                total,
                offset_y,
                800.0,
                TRANSCRIPT_CONTENT_PAD_TOP_PX,
                VIRTUAL_OVERSCAN_PX,
                anchor,
            );
            assert!(!plan.visible_range.is_empty());
            assert!(plan.visible_range.start >= window_start);
            assert!(plan.visible_range.end <= total);
            assert!(
                plan.visible_range.len() <= 40,
                "visible slice should stay bounded, got {}",
                plan.visible_range.len()
            );

            // Reconstruct rendered flex-column height with .gap_6() (24px between children).
            let mut rendered_h = 0.0f64;
            let mut child_count = 0usize;
            if let Some(top_h) = plan.top_spacer_px {
                rendered_h += top_h as f64;
                child_count += 1;
            }
            for i in plan.visible_range.clone() {
                rendered_h += idx.height_of(i) as f64;
                child_count += 1;
            }
            if let Some(bot_h) = plan.bottom_spacer_px {
                rendered_h += bot_h as f64;
                child_count += 1;
            }
            rendered_h += (child_count.saturating_sub(1) as f64) * 24.0;
            assert!(
                (rendered_h - expected_total).abs() < 0.5,
                "spacer total mismatch for anchor={anchor:?} offset={offset_y}: got={rendered_h} expected={expected_total}"
            );
        }
    }

    #[test]
    fn height_index_caps_measured_entries_and_evicts_farthest_with_delta() {
        let mut idx = TranscriptHeightIndex::new(24.0, 120.0);
        let mut eviction_seen = false;
        for i in 0..(MAX_MEASURED_HEIGHT_ENTRIES + 25) {
            let res = idx.record_measured_height(i, 200.0, MAX_MEASURED_HEIGHT_ENTRIES + 20);
            if let Some((evicted_idx, evicted_delta)) = res.evicted {
                eviction_seen = true;
                assert!(evicted_idx < 30, "expected farthest low index evicted, got {evicted_idx}");
                assert!((evicted_delta - (120.0 - 200.0)).abs() < 1e-4);
            }
        }
        assert!(eviction_seen);
        assert_eq!(idx.measured_count(), MAX_MEASURED_HEIGHT_ENTRIES);
    }

    #[test]
    fn height_index_truncate_from_preserves_surviving_entries() {
        let mut idx = TranscriptHeightIndex::new(24.0, 120.0);
        idx.record_measured_height(2, 300.0, 5);
        idx.record_measured_height(5, 450.0, 5);
        idx.record_measured_height(8, 500.0, 5);

        idx.truncate_from(5);
        assert_eq!(idx.measured_count(), 1);
        assert_eq!(idx.height_of(2), 300.0);
        assert_eq!(idx.height_of(5), 120.0);
        assert_eq!(idx.height_of(8), 120.0);
    }

    #[test]
    fn scroll_anchor_compensation_adjusts_only_above_viewport_when_idle() {
        let grown = HeightRecordResult {
            delta_px: 280.0,
            evicted: None,
        };
        // Row strictly above viewport while user is reading history -> exact +280px compensation.
        assert_eq!(
            scroll_anchor_delta_for_measurement(10, 15, grown, false, false, false),
            280.0
        );
        // Row inside or below viewport -> 0px compensation (expands downward naturally).
        assert_eq!(
            scroll_anchor_delta_for_measurement(15, 15, grown, false, false, false),
            0.0
        );
        assert_eq!(
            scroll_anchor_delta_for_measurement(20, 15, grown, false, false, false),
            0.0
        );
        // Suppressed during auto-follow, pointer drag, or programmatic scroll animation.
        assert_eq!(
            scroll_anchor_delta_for_measurement(10, 15, grown, true, false, false),
            0.0
        );
        assert_eq!(
            scroll_anchor_delta_for_measurement(10, 15, grown, false, true, false),
            0.0
        );
        assert_eq!(
            scroll_anchor_delta_for_measurement(10, 15, grown, false, false, true),
            0.0
        );
        // Includes evicted row above viewport too.
        let with_evict = HeightRecordResult {
            delta_px: 100.0,
            evicted: Some((2, -80.0)),
        };
        assert_eq!(
            scroll_anchor_delta_for_measurement(10, 15, with_evict, false, false, false),
            20.0
        );
    }

    #[test]
    fn find_earlier_prompt_scroll_y_handles_unmounted_prompts_and_promptless_threads() {
        let mut entries = Vec::new();
        for i in 0..200 {
            if i % 10 == 0 {
                entries.push(make_prompt(&format!("Prompt {i}")));
            } else {
                entries.push(make_agent_turn(&format!("t{i}"), "Lead", "Reply", vec![], false));
            }
        }
        let mut idx = TranscriptHeightIndex::new(24.0, 120.0);
        let max_y = idx.total_height_f64(0, entries.len()) as f32;
        // Start scrolled near the bottom (unmounted prompts above).
        let mut offset_y = -(max_y - 400.0);
        let mut jumps = 0usize;
        while let Some(next_y) = find_earlier_prompt_scroll_y(
            &entries,
            0,
            &mut idx,
            TRANSCRIPT_CONTENT_PAD_TOP_PX,
            offset_y,
            max_y,
        ) {
            assert!(next_y > offset_y, "Earlier jump must move toward 0.0");
            offset_y = next_y;
            jumps += 1;
            assert!(jumps <= 25, "should not loop infinitely");
        }
        assert!(jumps >= 18, "expected stepping back through ~20 prompts, got {jumps}");
        assert_eq!(offset_y, 0.0);

        // Prompt-less thread returns None cleanly.
        let no_prompts: Vec<FlightEntry> = (0..50)
            .map(|i| make_agent_turn(&format!("a{i}"), "Lead", "Body", vec![], false))
            .collect();
        assert_eq!(
            find_earlier_prompt_scroll_y(
                &no_prompts,
                0,
                &mut idx,
                TRANSCRIPT_CONTENT_PAD_TOP_PX,
                -1000.0,
                max_y,
            ),
            None
        );
    }

    #[test]
    fn incremental_markdown_refresh_matches_model_splitter_exactly() {
        let corpus = [
            "",
            "   \n\t  ",
            "Hello world",
            "\n\nLeading newlines\n\n",
            "   \nindented first line",
            "CRLF\r\nlines\r\nhere\r\n",
            "Before\n```rust\nfn main() {\n    println!(\"hi\");\n}\n```\nAfter",
            "Inline delegate.```mu_delegate\n[{\"role\":\"Worker\",\"task\":\"Do X\"}]\n```\nDone",
            "Unclosed fence\n```python\nx = 1\ny = 2",
            "Four ticks\n````md\n```rust\ncode\n```\n````\nTail prose",
            "Unicode 日本語 🚀\u{00A0}mid\u{3000}\n\nParagraph two with `inline` code.",
            "Trailing space   \nnext line\n",
            "Intro paragraph with `inline`.\n\nMore prose before fence.\n```rust\nfn add(a: i32, b: i32) -> i32 {\n    a + b\n}\n```\nFinal explanation with 日本語 🚀 streaming one by one.   \nNext\r\nline!```mu_delegate\n[{\"role\":\"W\",\"task\":\"T\"}]\n```\n````md\n```txt\nnested\n```\n````\nAll done.",
        ];

        // Stream every sample chunk-by-chunk across multiple chunk sizes (incl. whitespace,
        // CRLF, Unicode spaces, multi-byte UTF-8 boundaries, and fences split across chunks).
        for sample in corpus {
            for chunk_size in [1usize, 2, 3, 5, 13] {
                let mut entries = vec![make_agent_turn("s1", "Lead", "", vec![], true)];
                let mut cursor = 0usize;
                while cursor < sample.len() {
                    let mut next = (cursor + chunk_size).min(sample.len());
                    while !sample.is_char_boundary(next) {
                        next += 1;
                    }
                    if let FlightEntry::AgentTurn { body, .. } = &mut entries[0] {
                        body.push_str(&sample[cursor..next]);
                    }
                    cursor = next;
                    refresh_markdown_segments_in_range(&mut entries, 0..1);
                    if let FlightEntry::AgentTurn {
                        body,
                        parsed_segments,
                        parsed_body_len,
                        ..
                    } = &entries[0]
                    {
                        assert_eq!(*parsed_body_len, body.len());
                        assert_eq!(
                            parsed_segments,
                            &split_markdown_code_blocks(body),
                            "incremental mismatch on {sample:?} at chunk_size={chunk_size} cursor={cursor}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn viewport_plan_row_count_stays_o1_from_1k_to_100k() {
        let mut idx = TranscriptHeightIndex::default();
        let mut counts = Vec::new();
        for &n in &[1_000usize, 10_000, 100_000] {
            let tail = idx.plan_viewport(
                n - 40,
                n,
                0.0,
                860.0,
                TRANSCRIPT_CONTENT_PAD_TOP_PX + SHOW_EARLIER_CHROME_STRIDE_PX,
                VIRTUAL_OVERSCAN_PX,
                ViewportAnchor::Tail,
            );
            let top = idx.plan_viewport(
                4,
                n,
                0.0,
                860.0,
                TRANSCRIPT_CONTENT_PAD_TOP_PX + SHOW_EARLIER_CHROME_STRIDE_PX,
                VIRTUAL_OVERSCAN_PX,
                ViewportAnchor::Top,
            );
            assert!(tail.visible_range.len() <= 32);
            assert!(top.visible_range.len() <= 32);
            counts.push((tail.visible_range.len(), top.visible_range.len()));
        }
        assert_eq!(counts[0], counts[1]);
        assert_eq!(counts[1], counts[2]);
    }

    #[test]
    fn refresh_markdown_segments_in_range_leaves_offscreen_entries_untouched() {
        let mut entries: Vec<FlightEntry> = (0..1000)
            .map(|i| {
                make_agent_turn(
                    &format!("t{i}"),
                    "Lead",
                    &format!("Turn {i} prose\n```rust\nlet x = {i};\n```"),
                    vec![],
                    false,
                )
            })
            .collect();

        let updated = refresh_markdown_segments_in_range(&mut entries, 985..1000);
        assert_eq!(updated, 15);
        // Second call on same range is a 0-work no-op.
        assert_eq!(refresh_markdown_segments_in_range(&mut entries, 985..1000), 0);

        for (i, entry) in entries.iter().enumerate() {
            if let FlightEntry::AgentTurn {
                parsed_segments,
                parsed_body_len,
                body,
                ..
            } = entry
            {
                if i < 985 {
                    assert_eq!(*parsed_body_len, 0, "offscreen entry {i} must stay unparsed");
                    assert!(parsed_segments.is_empty());
                } else {
                    assert_eq!(*parsed_body_len, body.len());
                    assert_eq!(parsed_segments.len(), 2);
                }
            }
        }
    }

    #[test]
    fn code_line_count_and_preview_slice_match_std_lines_exactly() {
        let samples = [
            "",
            "one",
            "one\n",
            "one\r\n",
            "a\nb\nc",
            "\n\n\n",
            "a\r\nb\r\nc\r\nd\r\ne\r\nf\r\ng\r\nh",
        ];
        for s in samples {
            assert_eq!(count_code_lines(s), s.lines().count(), "count mismatch on {s:?}");
            for n in [0, 1, 3, 6, 10] {
                let got: Vec<&str> = slice_first_n_lines(s, n).lines().collect();
                let want: Vec<&str> = s.lines().take(n).collect();
                assert_eq!(got, want, "slice mismatch on {s:?} n={n}");
            }
        }

        let big_code: String = (1..=2000).map(|i| format!("let line_{i} = {i};\n")).collect();
        assert_eq!(count_code_lines(&big_code), 2000);
        let preview = slice_first_n_lines(&big_code, 6);
        assert_eq!(preview.lines().count(), 6);
        assert!(preview.len() < 200, "preview slice must not copy/include trailing lines");
    }

    #[test]
    fn precomputed_fold_and_approval_helpers_match_original_functions() {
        let entries = vec![
            make_prompt("P0"),
            make_agent_turn("t1", "Lead", "R1", vec![make_tool("c1", "Run", "cargo test")], false),
            make_prompt("P2"),
            make_agent_turn("t3", "Lead", "R3", vec![make_tool("c3", "Run", "git status")], false),
            FlightEntry::SystemNote {
                text: "done".into(),
                is_error: false,
            },
        ];
        let req = make_approval("c3", "Run git status", "git status");
        let newest = newest_turn_index(&entries);
        let host_fast = find_approval_host_turn_with_newest(&entries, newest, &req);
        let host_orig = find_approval_host_turn(&entries, &req);
        assert_eq!(host_fast, host_orig);

        let mut folded = HashSet::new();
        folded.insert(turn_fold_key("s1", 0));
        folded.insert(turn_fold_key("s1", 3));
        for i in 0..=entries.len() {
            assert_eq!(
                is_turn_foldable_with_newest(&entries, i, newest, host_fast),
                is_turn_foldable(&entries, i, host_orig)
            );
            assert_eq!(
                is_turn_effectively_folded_with_newest(&folded, "s1", &entries, i, newest, host_fast),
                is_turn_effectively_folded(&folded, "s1", &entries, i, host_orig)
            );
        }
    }

    fn build_synthetic_thread(n: usize) -> Vec<FlightEntry> {
        let code_40_lines: String = (0..40)
            .map(|l| format!("    let item_{l}: usize = compute_metric({l}, acc);\n"))
            .collect();
        let rich_body = format!(
            "Summary of changes and verification steps for this turn.\n\n```rust\nfn step(acc: usize) -> usize {{\n{code_40_lines}    acc\n}}\n```\n\nAll checks passed cleanly."
        );
        let mut entries = Vec::with_capacity(n);
        for i in 0..n {
            if i % 2 == 0 {
                entries.push(make_prompt(&format!("User prompt #{i}: inspect module {i}")));
            } else {
                entries.push(make_agent_turn(
                    &format!("turn-{i}"),
                    "Lead",
                    &rich_body,
                    vec![make_tool(&format!("tool-{i}"), "Edit", &format!("src/mod_{i}.rs"))],
                    false,
                ));
            }
        }
        entries
    }

    /// Reproducible synthetic 1k / 10k / 100k comparison: Baseline (pre-optimization algorithm)
    /// vs Optimized (virtualized viewport + bounded/incremental markdown + preview code slicing
    /// + precomputed frame context). Run manually with `-- --ignored --nocapture` to print the
    /// full timing table.
    #[test]
    #[ignore = "synthetic 1k/10k/100k transcript rendering benchmark contrasting baseline vs optimized paths"]
    fn synthetic_1k_10k_100k_baseline_vs_optimized_comparison() {
        const FLIGHT_PAGE: usize = 40;
        const PREVIEW_LINES: usize = 6;
        const VIEWPORT_H: f32 = 860.0;

        #[derive(Default)]
        struct BenchMetrics {
            entries_scanned: usize,
            rows_rendered: usize,
            md_parses: usize,
            code_lines_tokenized: usize,
            elapsed_us: u128,
        }

        let mut opt_rows_at_scale: Vec<(usize, usize)> = Vec::new();

        println!("\n=== Mu Transcript Rendering: Baseline vs Optimized (1k / 10k / 100k) ===");
        println!(
            "{:<7} | {:<18} | {:>10} {:>10} | {:>9} {:>9} | {:>10} {:>10} | {:>9}",
            "Entries",
            "Scenario",
            "BaseScan",
            "OptScan",
            "BaseRows",
            "OptRows",
            "Base(us)",
            "Opt(us)",
            "Speedup"
        );

        for &n in &[1_000usize, 10_000, 100_000] {
            // ----------------------------------------------------------------
            // 1. First display / Session switch (unparsed thread -> tail view)
            // ----------------------------------------------------------------
            let mut base_entries = build_synthetic_thread(n);
            let mut opt_entries = build_synthetic_thread(n);

            // Baseline: full-thread markdown refresh + render all 40 tail rows + full code lines.
            let t0 = Instant::now();
            let mut b1 = BenchMetrics::default();
            for e in &mut base_entries {
                b1.entries_scanned += 1;
                if let FlightEntry::AgentTurn {
                    body,
                    parsed_segments,
                    parsed_body_len,
                    ..
                } = e
                    && *parsed_body_len != body.len()
                {
                    *parsed_segments = split_markdown_code_blocks(body);
                    *parsed_body_len = body.len();
                    b1.md_parses += 1;
                }
            }
            let ws_tail = n.saturating_sub(FLIGHT_PAGE);
            for (i, e) in base_entries.iter().enumerate().skip(ws_tail) {
                b1.rows_rendered += 1;
                let _ = is_turn_foldable(&base_entries, i, None);
                if let FlightEntry::AgentTurn { parsed_segments, .. } = e {
                    for seg in parsed_segments {
                        if let MarkdownSegment::CodeBlock { code, .. } = seg {
                            // Baseline tokenized ALL lines of collapsed code blocks.
                            b1.code_lines_tokenized += code.lines().count();
                        }
                    }
                }
            }
            b1.elapsed_us = t0.elapsed().as_micros();

            // Optimized: O(1) tail viewport plan + bounded visible markdown refresh + 6-line preview.
            let t1 = Instant::now();
            let mut o1 = BenchMetrics::default();
            let mut height_index = TranscriptHeightIndex::default();
            let plan = height_index.plan_viewport(
                ws_tail,
                opt_entries.len(),
                0.0,
                VIEWPORT_H,
                TRANSCRIPT_CONTENT_PAD_TOP_PX + SHOW_EARLIER_CHROME_STRIDE_PX,
                VIRTUAL_OVERSCAN_PX,
                ViewportAnchor::Tail,
            );
            o1.entries_scanned = plan.visible_range.len();
            o1.md_parses =
                refresh_markdown_segments_in_range(&mut opt_entries, plan.visible_range.clone());
            let newest = newest_turn_index(&opt_entries);
            for i in plan.visible_range.clone() {
                o1.rows_rendered += 1;
                let _ = is_turn_foldable_with_newest(&opt_entries, i, newest, None);
                if let FlightEntry::AgentTurn { parsed_segments, .. } = &opt_entries[i] {
                    for seg in parsed_segments {
                        if let MarkdownSegment::CodeBlock { code, .. } = seg {
                            let lines = count_code_lines(code);
                            if lines > 24 {
                                o1.code_lines_tokenized +=
                                    slice_first_n_lines(code, PREVIEW_LINES).lines().count();
                            } else {
                                o1.code_lines_tokenized += lines;
                            }
                        }
                    }
                }
            }
            o1.elapsed_us = t1.elapsed().as_micros();

            assert!(o1.rows_rendered <= 32, "first display rendered too many rows at n={n}");
            assert!(o1.entries_scanned <= 32);
            assert!(o1.code_lines_tokenized < b1.code_lines_tokenized);
            // Verify offscreen entries remain completely untouched.
            let unparsed_offscreen = opt_entries[..plan.visible_range.start]
                .iter()
                .filter(|e| matches!(e, FlightEntry::AgentTurn { parsed_body_len: 0, .. }))
                .count();
            assert_eq!(
                unparsed_offscreen,
                opt_entries[..plan.visible_range.start]
                    .iter()
                    .filter(|e| matches!(e, FlightEntry::AgentTurn { .. }))
                    .count()
            );
            opt_rows_at_scale.push((n, o1.rows_rendered));

            let sp1 = (b1.elapsed_us.max(1) as f64) / (o1.elapsed_us.max(1) as f64);
            println!(
                "{:<7} | {:<18} | {:>10} {:>10} | {:>9} {:>9} | {:>10} {:>10} | {:>8.1}x",
                n,
                "FirstDisplay/Sw",
                b1.entries_scanned,
                o1.entries_scanned,
                b1.rows_rendered,
                o1.rows_rendered,
                b1.elapsed_us,
                o1.elapsed_us,
                sp1
            );

            // ----------------------------------------------------------------
            // 2. Search-hit reveal / History access at entry #5 (ws = 4..n)
            // ----------------------------------------------------------------
            let ws_reveal = 4usize;
            let t0 = Instant::now();
            let mut b2 = BenchMetrics::default();
            for e in &base_entries {
                b2.entries_scanned += 1;
                if let FlightEntry::AgentTurn {
                    body,
                    parsed_body_len,
                    ..
                } = e
                {
                    let _ = *parsed_body_len != body.len();
                }
            }
            // Baseline renders ALL entries from window_start (4) to n!
            for (i, e) in base_entries.iter().enumerate().skip(ws_reveal) {
                b2.rows_rendered += 1;
                let _ = is_turn_foldable(&base_entries, i, None);
                if let FlightEntry::AgentTurn { parsed_segments, .. } = e {
                    for seg in parsed_segments {
                        if let MarkdownSegment::CodeBlock { code, .. } = seg {
                            b2.code_lines_tokenized += code.lines().count();
                        }
                    }
                }
            }
            b2.elapsed_us = t0.elapsed().as_micros();

            let t1 = Instant::now();
            let mut o2 = BenchMetrics::default();
            let rev_plan = height_index.plan_viewport(
                ws_reveal,
                opt_entries.len(),
                0.0,
                VIEWPORT_H,
                TRANSCRIPT_CONTENT_PAD_TOP_PX + SHOW_EARLIER_CHROME_STRIDE_PX,
                VIRTUAL_OVERSCAN_PX,
                ViewportAnchor::Top,
            );
            o2.entries_scanned = rev_plan.visible_range.len();
            o2.md_parses = refresh_markdown_segments_in_range(
                &mut opt_entries,
                rev_plan.visible_range.clone(),
            );
            let newest = newest_turn_index(&opt_entries);
            for i in rev_plan.visible_range.clone() {
                o2.rows_rendered += 1;
                let _ = is_turn_foldable_with_newest(&opt_entries, i, newest, None);
                if let FlightEntry::AgentTurn { parsed_segments, .. } = &opt_entries[i] {
                    for seg in parsed_segments {
                        if let MarkdownSegment::CodeBlock { code, .. } = seg {
                            o2.code_lines_tokenized +=
                                slice_first_n_lines(code, PREVIEW_LINES).lines().count();
                        }
                    }
                }
            }
            o2.elapsed_us = t1.elapsed().as_micros();

            assert_eq!(b2.rows_rendered, n - ws_reveal);
            assert!(
                o2.rows_rendered <= 32,
                "search reveal must stay O(1) bounded, got {} at n={n}",
                o2.rows_rendered
            );
            let sp2 = (b2.elapsed_us.max(1) as f64) / (o2.elapsed_us.max(1) as f64);
            println!(
                "{:<7} | {:<18} | {:>10} {:>10} | {:>9} {:>9} | {:>10} {:>10} | {:>8.1}x",
                n,
                "RevealHistory#5",
                b2.entries_scanned,
                o2.entries_scanned,
                b2.rows_rendered,
                o2.rows_rendered,
                b2.elapsed_us,
                o2.elapsed_us,
                sp2
            );

            // ----------------------------------------------------------------
            // 3. Scrolling (20 frames across revealed thread: cold + warm)
            // ----------------------------------------------------------------
            let total_h = height_index.total_height_f64(ws_reveal, n) as f32;
            let frames = 20usize;

            let t0 = Instant::now();
            let mut b3 = BenchMetrics::default();
            let mut prompt_tops_map: BTreeMap<usize, f32> = (ws_reveal..n)
                .step_by(2)
                .map(|i| (i, (i - ws_reveal) as f32 * 144.0))
                .collect();
            for f in 0..frames {
                let off_y = -((f as f32 / frames as f32) * total_h);
                // Baseline: per-frame O(N) markdown check + prompt_tops.retain + Vec<f32> collect
                // + unvirtualized render pass over all (n - ws_reveal) rows.
                let mut stale = 0usize;
                for e in &base_entries {
                    b3.entries_scanned += 1;
                    if let FlightEntry::AgentTurn {
                        body,
                        parsed_body_len,
                        ..
                    } = e
                        && *parsed_body_len != body.len()
                    {
                        stale += 1;
                    }
                }
                prompt_tops_map.retain(|&idx, _| {
                    matches!(base_entries.get(idx), Some(FlightEntry::Prompt { .. }))
                });
                let tops: Vec<f32> = prompt_tops_map.values().copied().collect();
                let earlier = select_earlier_user_message_scroll_y(&tops, off_y, total_h);
                let mut foldable_count = 0usize;
                for i in ws_reveal..n {
                    b3.rows_rendered += 1;
                    if is_turn_foldable(&base_entries, i, None) {
                        foldable_count += 1;
                    }
                }
                std::hint::black_box((stale, earlier, foldable_count));
            }
            b3.elapsed_us = t0.elapsed().as_micros();

            let t1 = Instant::now();
            let mut o3 = BenchMetrics::default();
            for f in 0..frames {
                let off_y = -((f as f32 / frames as f32) * total_h);
                let p = height_index.plan_viewport(
                    ws_reveal,
                    n,
                    off_y,
                    VIEWPORT_H,
                    TRANSCRIPT_CONTENT_PAD_TOP_PX + SHOW_EARLIER_CHROME_STRIDE_PX,
                    VIRTUAL_OVERSCAN_PX,
                    ViewportAnchor::Offset,
                );
                o3.entries_scanned += p.visible_range.len();
                o3.md_parses +=
                    refresh_markdown_segments_in_range(&mut opt_entries, p.visible_range.clone());
                let newest = newest_turn_index(&opt_entries);
                let mut foldable_count = 0usize;
                for i in p.visible_range.clone() {
                    o3.rows_rendered += 1;
                    if is_turn_foldable_with_newest(&opt_entries, i, newest, None) {
                        foldable_count += 1;
                    }
                }
                let earlier = find_earlier_prompt_scroll_y(
                    &opt_entries,
                    ws_reveal,
                    &mut height_index,
                    p.header_offset_px,
                    off_y,
                    total_h,
                );
                std::hint::black_box((earlier, foldable_count));
            }
            o3.elapsed_us = t1.elapsed().as_micros();

            // Warm-scroll pass over the exact same 20 frames (already parsed rows).
            let t2 = Instant::now();
            let mut o3_warm = BenchMetrics::default();
            for f in 0..frames {
                let off_y = -((f as f32 / frames as f32) * total_h);
                let p = height_index.plan_viewport(
                    ws_reveal,
                    n,
                    off_y,
                    VIEWPORT_H,
                    TRANSCRIPT_CONTENT_PAD_TOP_PX + SHOW_EARLIER_CHROME_STRIDE_PX,
                    VIRTUAL_OVERSCAN_PX,
                    ViewportAnchor::Offset,
                );
                o3_warm.entries_scanned += p.visible_range.len();
                o3_warm.md_parses +=
                    refresh_markdown_segments_in_range(&mut opt_entries, p.visible_range.clone());
                let newest = newest_turn_index(&opt_entries);
                let mut foldable_count = 0usize;
                for i in p.visible_range.clone() {
                    o3_warm.rows_rendered += 1;
                    if is_turn_foldable_with_newest(&opt_entries, i, newest, None) {
                        foldable_count += 1;
                    }
                }
                let earlier = find_earlier_prompt_scroll_y(
                    &opt_entries,
                    ws_reveal,
                    &mut height_index,
                    p.header_offset_px,
                    off_y,
                    total_h,
                );
                std::hint::black_box((earlier, foldable_count));
            }
            o3_warm.elapsed_us = t2.elapsed().as_micros();

            assert!(o3.rows_rendered <= frames * 32);
            assert_eq!(o3_warm.md_parses, 0);
            let sp3 = (b3.elapsed_us.max(1) as f64) / (o3.elapsed_us.max(1) as f64);
            println!(
                "{:<7} | {:<18} | {:>10} {:>10} | {:>9} {:>9} | {:>10} {:>10} | {:>8.1}x",
                n,
                "Scroll20Cold",
                b3.entries_scanned,
                o3.entries_scanned,
                b3.rows_rendered,
                o3.rows_rendered,
                b3.elapsed_us,
                o3.elapsed_us,
                sp3
            );
            let sp3w = (b3.elapsed_us.max(1) as f64) / (o3_warm.elapsed_us.max(1) as f64);
            println!(
                "{:<7} | {:<18} | {:>10} {:>10} | {:>9} {:>9} | {:>10} {:>10} | {:>8.1}x",
                n,
                "Scroll20Warm",
                b3.entries_scanned,
                o3_warm.entries_scanned,
                b3.rows_rendered,
                o3_warm.rows_rendered,
                b3.elapsed_us,
                o3_warm.elapsed_us,
                sp3w
            );

            // ----------------------------------------------------------------
            // 4. Streaming (60 token deltas appended to tail AgentTurn)
            // ----------------------------------------------------------------
            let deltas = 60usize;
            if let Some(FlightEntry::AgentTurn { streaming, .. }) = base_entries.last_mut() {
                *streaming = true;
            }
            if let Some(FlightEntry::AgentTurn { streaming, .. }) = opt_entries.last_mut() {
                *streaming = true;
            }
            // Ensure tail is initially parsed in opt_entries before streaming deltas begin.
            let init_tail = height_index.plan_viewport(
                ws_tail,
                n,
                0.0,
                VIEWPORT_H,
                TRANSCRIPT_CONTENT_PAD_TOP_PX + SHOW_EARLIER_CHROME_STRIDE_PX,
                VIRTUAL_OVERSCAN_PX,
                ViewportAnchor::Tail,
            );
            refresh_markdown_segments_in_range(&mut opt_entries, init_tail.visible_range.clone());

            let t0 = Instant::now();
            let mut b4 = BenchMetrics::default();
            for d in 0..deltas {
                if let Some(FlightEntry::AgentTurn { body, .. }) = base_entries.last_mut() {
                    body.push_str(&format!(" token_{d}"));
                }
                for e in &mut base_entries {
                    b4.entries_scanned += 1;
                    if let FlightEntry::AgentTurn {
                        body,
                        parsed_segments,
                        parsed_body_len,
                        ..
                    } = e
                        && *parsed_body_len != body.len()
                    {
                        *parsed_segments = split_markdown_code_blocks(body);
                        *parsed_body_len = body.len();
                        b4.md_parses += 1;
                    }
                }
                b4.rows_rendered += FLIGHT_PAGE;
            }
            b4.elapsed_us = t0.elapsed().as_micros();

            let t1 = Instant::now();
            let mut o4 = BenchMetrics::default();
            for d in 0..deltas {
                if let Some(FlightEntry::AgentTurn { body, .. }) = opt_entries.last_mut() {
                    body.push_str(&format!(" token_{d}"));
                }
                let p = height_index.plan_viewport(
                    ws_tail,
                    n,
                    0.0,
                    VIEWPORT_H,
                    TRANSCRIPT_CONTENT_PAD_TOP_PX + SHOW_EARLIER_CHROME_STRIDE_PX,
                    VIRTUAL_OVERSCAN_PX,
                    ViewportAnchor::Tail,
                );
                o4.entries_scanned += p.visible_range.len();
                o4.md_parses +=
                    refresh_markdown_segments_in_range(&mut opt_entries, p.visible_range.clone());
                o4.rows_rendered += p.visible_range.len();
            }
            o4.elapsed_us = t1.elapsed().as_micros();

            // Verify final streamed segments match baseline bit-for-bit!
            match (base_entries.last(), opt_entries.last()) {
                (
                    Some(FlightEntry::AgentTurn {
                        parsed_segments: base_segs,
                        ..
                    }),
                    Some(FlightEntry::AgentTurn {
                        parsed_segments: opt_segs,
                        ..
                    }),
                ) => assert_eq!(base_segs, opt_segs),
                _ => panic!("expected trailing AgentTurn"),
            }
            assert!(o4.rows_rendered < b4.rows_rendered);
            assert!(o4.entries_scanned <= deltas * 32);

            let sp4 = (b4.elapsed_us.max(1) as f64) / (o4.elapsed_us.max(1) as f64);
            println!(
                "{:<7} | {:<18} | {:>10} {:>10} | {:>9} {:>9} | {:>10} {:>10} | {:>8.1}x",
                n,
                "Stream60Deltas",
                b4.entries_scanned,
                o4.entries_scanned,
                b4.rows_rendered,
                o4.rows_rendered,
                b4.elapsed_us,
                o4.elapsed_us,
                sp4
            );
        }

        // Strict O(1) scaling invariant: rendered row count at 100k equals 1k.
        assert_eq!(opt_rows_at_scale[0].1, opt_rows_at_scale[1].1);
        assert_eq!(opt_rows_at_scale[1].1, opt_rows_at_scale[2].1);
    }

    #[test]
    fn a_wheel_notch_glides_and_arrives_exactly() {
        use gpui_kit::{Modifiers, Point, ScrollDelta, ScrollEvent, WheelGlide, point};
        use std::time::Duration;
        let run = |frame_ms: f32| {
            let mut glide = WheelGlide::default();
            glide.push(point(0., -3.), Modifiers::default());
            let mut steps = vec![];
            while glide.is_moving() {
                steps.push(glide.step(Duration::from_secs_f32(frame_ms / 1000.)).y);
            }
            steps
        };
        for frame_ms in [4., 6.94, 16.67] {
            let steps = run(frame_ms);
            let time = steps.len() as f32 * frame_ms;
            assert!((steps.iter().sum::<f32>() + 3.).abs() < 1e-3 && steps.iter().all(|s| *s < 0.), "{steps:?}");
            assert!((120. ..320.).contains(&time), "{time} ms");
            assert!(steps.iter().all(|s| s.abs() < 1.), "no jump: {steps:?}");
        }
        // Turning around answers at once, and the first small step upwards already ends auto-follow.
        let mut glide = WheelGlide::default();
        glide.push(point(0., -3.), Modifiers::default());
        glide.step(Duration::from_millis(30));
        glide.push(point(0., 3.), Modifiers::default());
        let first = glide.step(Duration::from_millis(4)).y;
        assert!(first > 0. && !next_auto_follow_after_scroll(-1000., 1000., first));
        // Small touchpad steps and Ctrl + wheel are passed on as they are.
        let event = |y: f32, control: bool| ScrollEvent {
            delta: ScrollDelta::Lines(Point { x: 0., y }),
            modifiers: Modifiers { control, ..Default::default() },
            ..Default::default()
        };
        assert!(WheelGlide::lines(&event(3., false)).is_some());
        assert!(WheelGlide::lines(&event(0.2, false)).is_none() && WheelGlide::lines(&event(3., true)).is_none());
    }
}
