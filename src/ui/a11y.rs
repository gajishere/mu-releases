//! Shared desktop GPUI keyboard accessibility, focus-ring, and interaction-hardening helpers.
//!
//! Keeps keyboard activation, focus-scoping, ARIA role/label metadata, and armed approval
//! keyboard verification consistent across approvals, Settings, and New Session workflows.

use gpui_kit::{
    App, BoxShadow, Div, FocusHandle, InteractiveElement, Keystroke, Rgba, Role, SharedString,
    Stateful, StatefulInteractiveElement, Styled, Toggled, Window, point, px,
};

use crate::ui::transcript_nav::{
    ApprovalButton, ArmedButtonPress, record_approval_mouse_down, should_resolve_approval_mouse_up,
};

/// Unmodified keyboard activation keys supported by focused interactive controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivationKey {
    Enter,
    Space,
}

/// Recorded key-down on an armed approval button; key-up resolves only on an exact match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArmedKeyPress {
    pub press: ArmedButtonPress,
    pub key: ActivationKey,
}

/// Returns `Some(ActivationKey)` for an unmodified Enter or Space keystroke.
/// Rejects Ctrl, Alt, Shift, Platform, and Function modifiers so shortcuts never activate controls.
pub fn activation_key(ks: &Keystroke) -> Option<ActivationKey> {
    if ks.modifiers.control
        || ks.modifiers.alt
        || ks.modifiers.shift
        || ks.modifiers.platform
        || ks.modifiers.function
    {
        return None;
    }
    if ks.key.eq_ignore_ascii_case("enter") {
        Some(ActivationKey::Enter)
    } else if ks.key.eq_ignore_ascii_case("space") {
        Some(ActivationKey::Space)
    } else {
        None
    }
}

/// Returns `Some(backwards)` for Tab (`Some(false)`) or Shift+Tab (`Some(true)`).
/// Returns `None` when Ctrl, Alt, Platform, or Function modifiers are held or for other keys.
pub fn tab_navigation_direction(ks: &Keystroke) -> Option<bool> {
    if ks.modifiers.control
        || ks.modifiers.alt
        || ks.modifiers.platform
        || ks.modifiers.function
    {
        return None;
    }
    if ks.key.eq_ignore_ascii_case("tab") {
        Some(ks.modifiers.shift)
    } else {
        None
    }
}

/// Records an approval button keyboard press on key-down ONLY when armed, no modal overlay is open,
/// and the keystroke is an unmodified Enter or Space.
pub fn record_approval_key_down(
    session_id: &str,
    request_id: &str,
    button: ApprovalButton,
    ks: &Keystroke,
    armed: bool,
    modal_overlay_open: bool,
) -> Option<ArmedKeyPress> {
    if modal_overlay_open {
        return None;
    }
    let key = activation_key(ks)?;
    let press = record_approval_mouse_down(session_id, request_id, button, armed)?;
    Some(ArmedKeyPress { press, key })
}

/// Resolves an approval on key-up ONLY when still armed, no modal overlay is open, and the
/// released key matches the recorded armed key-down on the exact same session, request, and button.
pub fn should_resolve_approval_key_up(
    pressed: Option<&ArmedKeyPress>,
    session_id: &str,
    request_id: &str,
    button: ApprovalButton,
    ks: &Keystroke,
    armed: bool,
    modal_overlay_open: bool,
) -> bool {
    if modal_overlay_open {
        return false;
    }
    let Some(key) = activation_key(ks) else {
        return false;
    };
    let Some(recorded) = pressed else {
        return false;
    };
    if recorded.key != key {
        return false;
    }
    should_resolve_approval_mouse_up(
        Some(&recorded.press),
        session_id,
        request_id,
        button,
        armed,
    )
}

/// Pure guard: returns true when background approval controls may be focused or activated.
pub fn approval_controls_interactive(modal_overlay_open: bool) -> bool {
    !modal_overlay_open
}

/// Pure guard: returns true when Settings controls may be focused or activated.
/// Blocks activation when Settings is closed or covered by Theme Studio.
pub fn settings_controls_interactive(settings_open: bool, theme_studio_open: bool) -> bool {
    settings_open && !theme_studio_open
}

/// Pure guard: returns true when New Session modal choices may be focused or activated.
pub fn new_session_controls_interactive(new_session_modal_open: bool) -> bool {
    new_session_modal_open
}

/// Inset 2px keyboard focus ring that never shifts layout and never clips inside overflow containers.
pub fn focus_ring_shadow(ring: Rgba) -> BoxShadow {
    BoxShadow {
        color: ring.into(),
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(2.),
        inset: true,
    }
}

/// Applies a keyboard-only visible focus ring (`:focus-visible`) to an interactive element.
pub fn with_focus_ring<E: InteractiveElement>(el: E, ring: Rgba) -> E {
    el.focus_visible(move |style| style.shadow(vec![focus_ring_shadow(ring)]))
}

/// Configures a `Stateful<Div>` as a keyboard-accessible button with tab stop, visible focus ring,
/// button role, and descriptive accessible name.
pub fn a11y_button(
    el: Stateful<Div>,
    ring: Rgba,
    label: impl Into<SharedString>,
    interactive: bool,
) -> Stateful<Div> {
    let el = if interactive {
        el.tab_index(0)
    } else {
        el.tab_stop(false)
    };
    with_focus_ring(el, ring)
        .role(Role::Button)
        .aria_label(label)
}

/// Configures a `Stateful<Div>` as a keyboard-accessible toggle switch with `Role::Switch`,
/// toggled state, tab stop, visible focus ring, and descriptive accessible name.
pub fn a11y_switch(
    el: Stateful<Div>,
    ring: Rgba,
    label: impl Into<SharedString>,
    checked: bool,
    interactive: bool,
) -> Stateful<Div> {
    let el = if interactive {
        el.tab_index(0)
    } else {
        el.tab_stop(false)
    };
    with_focus_ring(el, ring)
        .role(Role::Switch)
        .aria_label(label)
        .aria_toggled(if checked {
            Toggled::True
        } else {
            Toggled::False
        })
}

/// Configures a `Stateful<Div>` as a keyboard-accessible tab with `Role::Tab`, selected state,
/// tab stop, visible focus ring, and descriptive accessible name.
pub fn a11y_tab(
    el: Stateful<Div>,
    ring: Rgba,
    label: impl Into<SharedString>,
    selected: bool,
    interactive: bool,
) -> Stateful<Div> {
    let el = if interactive {
        el.tab_index(0)
    } else {
        el.tab_stop(false)
    };
    with_focus_ring(el, ring)
        .role(Role::Tab)
        .aria_label(label)
        .aria_selected(selected)
}

/// Configures a `Stateful<Div>` as a keyboard-accessible picker/radio option with `Role::RadioButton`,
/// selected state, tab stop, visible focus ring, and descriptive accessible name.
pub fn a11y_option(
    el: Stateful<Div>,
    ring: Rgba,
    label: impl Into<SharedString>,
    selected: bool,
    interactive: bool,
) -> Stateful<Div> {
    let el = if interactive {
        el.tab_index(0)
    } else {
        el.tab_stop(false)
    };
    with_focus_ring(el, ring)
        .role(Role::RadioButton)
        .aria_label(label)
        .aria_selected(selected)
}

/// Advances keyboard focus to the next or previous tab stop while keeping focus strictly inside
/// `scope` (modal focus trap). Falls back to `scope` itself if no child tab stop is reachable.
pub fn cycle_focus_in_scope(
    scope: &FocusHandle,
    backwards: bool,
    window: &mut Window,
    cx: &mut App,
) {
    if !scope.is_focused(window) && !scope.contains_focused(window, cx) {
        scope.focus(window, cx);
    }
    let mut visited = Vec::new();
    loop {
        if backwards {
            window.focus_prev(cx);
        } else {
            window.focus_next(cx);
        }
        let focused = window.focused(cx);
        if scope.contains_focused(window, cx) && !scope.is_focused(window) {
            break;
        }
        if visited.contains(&focused) || visited.len() >= 256 {
            scope.focus(window, cx);
            break;
        }
        visited.push(focused);
    }
}

/// Moves focus into a newly opened modal once its first frame has painted its tab stops.
/// If another control inside the modal was already focused, leaves focus there.
pub fn schedule_initial_scope_focus(scope: FocusHandle, window: &mut Window, cx: &mut App) {
    window.defer(cx, move |window, cx| {
        if !scope.is_focused(window) {
            return;
        }
        cycle_focus_in_scope(&scope, false, window, cx);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::Modifiers;

    fn ks(key: &str, shift: bool, control: bool, alt: bool) -> Keystroke {
        Keystroke {
            modifiers: Modifiers {
                control,
                alt,
                shift,
                platform: false,
                function: false,
            },
            key: key.to_string(),
            key_char: None,
        }
    }

    #[test]
    fn activation_key_accepts_only_unmodified_enter_and_space() {
        assert_eq!(
            activation_key(&ks("enter", false, false, false)),
            Some(ActivationKey::Enter)
        );
        assert_eq!(
            activation_key(&ks("space", false, false, false)),
            Some(ActivationKey::Space)
        );
        assert_eq!(activation_key(&ks("enter", true, false, false)), None);
        assert_eq!(activation_key(&ks("enter", false, true, false)), None);
        assert_eq!(activation_key(&ks("space", false, false, true)), None);
        assert_eq!(activation_key(&ks("tab", false, false, false)), None);
        assert_eq!(activation_key(&ks("a", false, false, false)), None);
    }

    #[test]
    fn tab_navigation_direction_handles_tab_and_shift_tab_only() {
        assert_eq!(
            tab_navigation_direction(&ks("tab", false, false, false)),
            Some(false)
        );
        assert_eq!(
            tab_navigation_direction(&ks("tab", true, false, false)),
            Some(true)
        );
        assert_eq!(
            tab_navigation_direction(&ks("tab", false, true, false)),
            None
        );
        assert_eq!(
            tab_navigation_direction(&ks("tab", false, false, true)),
            None
        );
        assert_eq!(
            tab_navigation_direction(&ks("enter", false, false, false)),
            None
        );
    }

    #[test]
    fn armed_approval_keyboard_activation_enforces_arming_release_and_overlay_guards() {
        let enter = ks("enter", false, false, false);
        let space = ks("space", false, false, false);
        let ctrl_enter = ks("enter", false, true, false);

        // Unarmed key-down must never record a press, even if armed by key-up.
        assert_eq!(
            record_approval_key_down("s1", "req-1", ApprovalButton::Approve, &enter, false, false),
            None
        );

        // Modal overlay open must block both key-down and key-up.
        assert_eq!(
            record_approval_key_down("s1", "req-1", ApprovalButton::Approve, &enter, true, true),
            None
        );

        // Modified Enter must never record.
        assert_eq!(
            record_approval_key_down(
                "s1",
                "req-1",
                ApprovalButton::Approve,
                &ctrl_enter,
                true,
                false
            ),
            None
        );

        // Armed Enter down + matching Enter up resolves.
        let armed_enter =
            record_approval_key_down("s1", "req-1", ApprovalButton::Approve, &enter, true, false)
                .expect("armed enter should record");
        assert!(should_resolve_approval_key_up(
            Some(&armed_enter),
            "s1",
            "req-1",
            ApprovalButton::Approve,
            &enter,
            true,
            false
        ));

        // Mismatched key (Enter down, Space up) must NOT resolve.
        assert!(!should_resolve_approval_key_up(
            Some(&armed_enter),
            "s1",
            "req-1",
            ApprovalButton::Approve,
            &space,
            true,
            false
        ));

        // Stale request id must NOT resolve.
        assert!(!should_resolve_approval_key_up(
            Some(&armed_enter),
            "s1",
            "req-2",
            ApprovalButton::Approve,
            &enter,
            true,
            false
        ));

        // Different button must NOT resolve.
        assert!(!should_resolve_approval_key_up(
            Some(&armed_enter),
            "s1",
            "req-1",
            ApprovalButton::ApproveAndBypass,
            &enter,
            true,
            false
        ));

        // Overlay opening between key-down and key-up must block resolution.
        assert!(!should_resolve_approval_key_up(
            Some(&armed_enter),
            "s1",
            "req-1",
            ApprovalButton::Approve,
            &enter,
            true,
            true
        ));

        // Disarming before key-up (e.g., card moved) must block resolution.
        assert!(!should_resolve_approval_key_up(
            Some(&armed_enter),
            "s1",
            "req-1",
            ApprovalButton::Approve,
            &enter,
            false,
            false
        ));
    }

    #[test]
    fn workflow_interactivity_guards_block_background_controls() {
        assert!(approval_controls_interactive(false));
        assert!(!approval_controls_interactive(true));

        assert!(settings_controls_interactive(true, false));
        assert!(!settings_controls_interactive(false, false));
        assert!(!settings_controls_interactive(true, true));

        assert!(new_session_controls_interactive(true));
        assert!(!new_session_controls_interactive(false));
    }
}
