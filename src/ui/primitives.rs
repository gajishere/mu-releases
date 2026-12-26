//! Shared UI primitives for Mu.
//!
//! Visual rules:
//! - Card: `bg_0` fill + 1px `line_strong` border + `bg_1` header band.
//! - Section label: `section_label` (10.5px medium UPPERCASE `ink_3`).
//! - Status/metadata chip: `status_badge` (borderless soft fill, never a bordered chip).
//! - Buttons: `action_button` variants (`Primary` `ink_1` on `bg_0`, `Secondary`, `Ghost`,
//!   `AccentSoft` for the one accent action in a card, `Danger`; solid `signal` only for an
//!   armed confirm / stop).
//! - On/off mode: `chrome_pill` (ghost off, `signal_soft` + `signal_soft_fg` on).
//! - Icon button: `icon_button`.
//! - Accent text on a soft fill always uses `signal_soft_fg`, never raw `signal`.
//! - Colours come only from `OledPalette`, never a literal.
//! - Rows inside a card are separated by a 1px `line`, never nested bordered cards.

use gpui_kit::{
    Div, ElementId, InteractiveElement as _, ParentElement as _, Pixels, Rgba, SharedString,
    Stateful, StatefulInteractiveElement as _, Styled, component::StyledExt as _, div, px,
};

use crate::ui::palette::OledPalette;

/// Unified button variants for Mu's interface.
/// Reusable across top bar, composer, inspector, drawers, and future controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum ButtonVariant {
    Primary,
    Secondary,
    Ghost,
    AccentSoft,
    Danger,
}

/// Semantic tone for compact status badges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum BadgeTone {
    Neutral,
    Accent,
    Success,
    Warning,
    Danger,
}

/// Compact square icon button (ghost at rest, soft surface on hover, tactile active press).
pub fn icon_button(
    id: impl Into<ElementId>,
    p: &OledPalette,
    size_px: f32,
    active: bool,
    radius: Pixels,
) -> Stateful<Div> {
    icon_button_fluid(id, p, size_px, active, radius, false)
}

/// Opt-in Fluid-aware [`icon_button`]. When `fluid` is `false`, renders identically to
/// [`icon_button`]; when `fluid` is `true`, omits static `.hover()`/`.active()` overrides so the
/// caller's Fluid hover/press tracks drive background and opacity smoothly without snapping.
pub fn icon_button_fluid(
    id: impl Into<ElementId>,
    p: &OledPalette,
    size_px: f32,
    active: bool,
    radius: Pixels,
    fluid: bool,
) -> Stateful<Div> {
    let hover_bg = p.hover;
    let focus_ring = p.ui.focus;
    let btn = div()
        .id(id)
        .flex_shrink_0()
        .w(px(size_px))
        .h(px(size_px))
        .rounded(radius)
        .bg(if active { p.bg_2 } else { p.bg_0 })
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .focus_visible(move |s| s.border_1().border_color(focus_ring));
    if fluid {
        btn
    } else {
        btn.hover(move |s| s.bg(hover_bg))
            .active(|s| crate::ui::theme::press(s, 0.76))
    }
}

/// Quiet toolbar / composer toggle pill:
/// - Borderless ghost at rest to minimize chrome noise
/// - Soft elevated surface on hover
/// - Restrained accent tint when active
/// - Tactile press feedback via `.active()`
pub fn chrome_pill(
    id: impl Into<ElementId>,
    p: &OledPalette,
    active: bool,
    radius: Pixels,
) -> Stateful<Div> {
    chrome_pill_fluid(id, p, active, radius, false)
}

/// Opt-in Fluid-aware [`chrome_pill`]. When `fluid` is `false`, renders identically to
/// [`chrome_pill`]; when `fluid` is `true`, omits static `.hover()`/`.active()` overrides so the
/// caller's Fluid hover/press tracks drive background and opacity smoothly without snapping.
pub fn chrome_pill_fluid(
    id: impl Into<ElementId>,
    p: &OledPalette,
    active: bool,
    radius: Pixels,
    fluid: bool,
) -> Stateful<Div> {
    let hover_bg = p.hover;
    let active_bg = p.signal_soft;
    let base_bg = if active { active_bg } else { p.bg_0 };
    let focus_ring = p.ui.focus;

    let pill = div()
        .id(id)
        .flex_shrink_0()
        .h(px(26.))
        .px(px(8.))
        .rounded(radius)
        .bg(base_bg)
        .flex()
        .items_center()
        .gap_1p5()
        .cursor_pointer()
        .focus_visible(move |s| s.border_1().border_color(focus_ring));
    if fluid {
        pill
    } else {
        pill.hover(move |s| s.bg(hover_bg))
            .active(|s| crate::ui::theme::press(s, 0.78))
    }
}

/// Resolves `(bg, fg, border, hover_bg)` for an [`action_button`] variant.
pub fn action_button_colors(
    p: &OledPalette,
    variant: ButtonVariant,
) -> (Rgba, Rgba, Option<Rgba>, Rgba) {
    match variant {
        ButtonVariant::Primary => (p.ink_1, if p.ui.main.is_some() { p.ui.accent_fg } else { p.ui.base }, None, p.ink_2),
        ButtonVariant::Secondary => {
            (p.ui.quiet.unwrap_or(p.bg_2), p.ui.quiet_fg.unwrap_or(p.ink_1), Some(p.ui.outline.unwrap_or(p.line_strong)), p.hover)
        }
        ButtonVariant::Ghost => (p.bg_0, p.ink_2, None, p.hover),
        ButtonVariant::AccentSoft => (p.signal_soft, p.signal_soft_fg, Some(p.signal), p.hover),
        ButtonVariant::Danger => (p.diff_del_bg, p.diff_del_fg, Some(p.signal), p.hover),
    }
}

/// Unified action button with consistent typography, height, and press feedback.
pub fn action_button(
    id: impl Into<ElementId>,
    p: &OledPalette,
    variant: ButtonVariant,
    label: impl Into<String>,
    font_size: Pixels,
    radius: Pixels,
) -> Stateful<Div> {
    action_button_fluid(id, p, variant, label, font_size, radius, false)
}

/// Opt-in Fluid-aware [`action_button`]. When `fluid` is `false`, renders identically to
/// [`action_button`]; when `fluid` is `true`, omits static `.hover()`/`.active()` overrides so
/// the caller's Fluid hover/press tracks drive background and opacity smoothly.
pub fn action_button_fluid(
    id: impl Into<ElementId>,
    p: &OledPalette,
    variant: ButtonVariant,
    label: impl Into<String>,
    font_size: Pixels,
    radius: Pixels,
    fluid: bool,
) -> Stateful<Div> {
    let (bg, fg, border, hover_bg) = action_button_colors(p, variant);
    let accent_hover = p.ui.accent_hover;
    let focus_ring = p.ui.focus;

    let mut btn = div()
        .id(id)
        .flex_shrink_0()
        .px(px(9.))
        .py(px(4.))
        .rounded(radius)
        .bg(bg)
        .flex()
        .items_center()
        .justify_center()
        .gap_1p5()
        .cursor_pointer()
        .focus_visible(move |s| s.border_1().border_color(focus_ring));
    if let Some(main) = p.ui.main.filter(|_| variant == ButtonVariant::Primary) {
        btn = btn.bg(main);
    }

    if !fluid {
        btn = btn
            .hover(move |s| {
                if matches!(variant, ButtonVariant::Primary) {
                    match accent_hover {
                        Some(c) => s.bg(c),
                        None => s.opacity(0.9),
                    }
                } else {
                    s.bg(hover_bg)
                }
            })
            .active(|s| crate::ui::theme::press(s, 0.76));
    }

    if let Some(bc) = border {
        btn = btn.border_1().border_color(bc);
    }

    crate::ui::theme::button(btn).child(
        div()
            .text_size(font_size)
            .font_medium()
            .text_color(fg)
            .child(label.into()),
    )
}

/// Resolves `(bg, fg)` for a [`status_badge`] tone.
pub fn badge_tone_colors(p: &OledPalette, tone: BadgeTone) -> (Rgba, Rgba) {
    match tone {
        BadgeTone::Neutral => (p.bg_2, p.ink_2),
        BadgeTone::Accent => (p.signal_soft, p.signal_soft_fg),
        BadgeTone::Success => (p.diff_add_bg, p.diff_add_fg),
        BadgeTone::Warning => (p.warn_bg, p.warn_fg),
        BadgeTone::Danger => (p.diff_del_bg, p.diff_del_fg),
    }
}

/// Subtle, low-noise status badge without heavy borders.
#[allow(dead_code)]
pub fn status_badge(p: &OledPalette, label: impl Into<String>, tone: BadgeTone) -> Div {
    let (bg, fg) = badge_tone_colors(p, tone);

    div()
        .px(px(6.))
        .py(px(1.5))
        .rounded(crate::ui::palette::corner(4.))
        .bg(bg)
        .text_size(crate::ui::theme::ts(10.5))
        .font_medium()
        .text_color(fg)
        .child(label.into())
}

/// Quiet section label (10.5px medium `ink_3`).
/// Does not change case; callers pass the text as it should read.
pub fn section_label(p: &OledPalette, text: impl Into<SharedString>) -> Div {
    div()
        .text_size(crate::ui::theme::ts(10.5))
        .font_medium()
        .text_color(p.ink_3)
        .child(text.into())
}

/// Quiet keyboard shortcut chip (e.g. `Ctrl+K`, `Esc`, `@`).
pub fn kbd_chip(p: &OledPalette, label: impl Into<String>) -> Div {
    div()
        .px(px(5.5))
        .py(px(1.5))
        .rounded(crate::ui::palette::corner(4.))
        .bg(p.bg_2)
        .border_1()
        .border_color(p.line)
        .text_size(crate::ui::theme::ts(10.5))
        .font_medium()
        .text_color(p.ink_2)
        .child(label.into())
}

/// Restrained surface card container (hairline border, no decorative accent bars).
pub fn surface_card(p: &OledPalette, elevated: bool, radius: Pixels) -> Div {
    div()
        .w_full()
        .rounded(radius)
        .bg(if elevated { p.bg_2 } else { p.bg_1 })
        .border_1()
        .border_color(if elevated { p.line_strong } else { p.line })
        .overflow_hidden()
        .flex()
        .flex_col()
}

/// Calm interactive shortcut hint button for empty states.
pub fn empty_state_hint(
    id: impl Into<ElementId>,
    p: &OledPalette,
    shortcut: &str,
    label: &str,
) -> Stateful<Div> {
    let hover_bg = p.hover;
    div()
        .id(id)
        .flex_shrink_0()
        .px(px(6.))
        .py(px(3.))
        .rounded(crate::ui::palette::corner(6.))
        .flex()
        .items_center()
        .gap_1p5()
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .active(|s| crate::ui::theme::press(s, 0.78))
        .child(kbd_chip(p, shortcut))
        .child(
            div()
                .text_size(crate::ui::theme::ts(11.5))
                .text_color(p.ink_2)
                .child(label.to_string()),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AppearanceSettings, SurfaceTheme};
    use crate::ui::palette::{ACCENT_PRESETS, WCAG_AA_NORMAL_TEXT, blend_over, wcag_contrast};

    #[test]
    fn button_and_badge_enums_cover_all_tones() {
        let p = OledPalette::from_appearance(&AppearanceSettings::default());
        let _ = kbd_chip(&p, "Ctrl+K");
        let _ = empty_state_hint("empty-hint-test", &p, "Ctrl+K", "Palette");
        let _ = status_badge(&p, "Ready", BadgeTone::Neutral);
        let _ = status_badge(&p, "Live", BadgeTone::Accent);
        let _ = section_label(&p, "SECTION");
        let _ = surface_card(&p, false, crate::ui::palette::corner(8.));
    }

    #[test]
    fn primitives_soft_accent_and_warning_meet_wcag_aa_composited() {
        for theme in SurfaceTheme::all() {
            for (_, hex) in ACCENT_PRESETS {
                let p = OledPalette::from_appearance(&AppearanceSettings {
                    theme,
                    accent_hex: hex.to_string(),
                    ..AppearanceSettings::default()
                });

                for base in [p.bg_0, p.bg_1, p.bg_2] {
                    for variant in [
                        ButtonVariant::Primary,
                        ButtonVariant::Secondary,
                        ButtonVariant::Ghost,
                        ButtonVariant::AccentSoft,
                        ButtonVariant::Danger,
                    ] {
                        let (bg, fg, _, _) = action_button_colors(&p, variant);
                        let composited = blend_over(bg, base);
                        let ratio = wcag_contrast(fg, composited);
                        assert!(
                            ratio >= WCAG_AA_NORMAL_TEXT,
                            "action_button {:?} on {:?} ({}) = {:.2}:1 < 4.5:1",
                            variant,
                            theme,
                            hex,
                            ratio
                        );
                    }

                    for tone in [
                        BadgeTone::Neutral,
                        BadgeTone::Accent,
                        BadgeTone::Success,
                        BadgeTone::Warning,
                        BadgeTone::Danger,
                    ] {
                        let (bg, fg) = badge_tone_colors(&p, tone);
                        let composited = blend_over(bg, base);
                        let ratio = wcag_contrast(fg, composited);
                        assert!(
                            ratio >= WCAG_AA_NORMAL_TEXT,
                            "status_badge {:?} on {:?} ({}) = {:.2}:1 < 4.5:1",
                            tone,
                            theme,
                            hex,
                            ratio
                        );
                    }
                }
            }
        }
    }
}
