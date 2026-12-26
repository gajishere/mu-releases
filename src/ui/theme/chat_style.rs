//! The six ways a conversation is laid out. They only change boxes and lines: the same text views stay
//! in place, so a switch while an answer arrives keeps the selection, the scroll and the message box.

use gpui_kit::{Rgba, Styled, px, relative};

use super::shadow;
use super::tokens::{Area, Role};
use crate::ui::palette::OledPalette;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ChatStyle {
    #[default]
    Classic,
    Document,
    Bubbles,
    Cards,
    Minimal,
    Terminal,
}

const CLEAR: Rgba = Rgba { r: 0., g: 0., b: 0., a: 0. };

impl ChatStyle {
    pub fn now() -> Self {
        match super::choice(Area::Chat, Role::Style).as_deref() {
            Some("document") => Self::Document,
            Some("bubbles") => Self::Bubbles,
            Some("cards") => Self::Cards,
            Some("minimal") => Self::Minimal,
            Some("terminal") => Self::Terminal,
            _ => Self::Classic,
        }
    }

    pub fn is_bubbles(self) -> bool {
        self == Self::Bubbles
    }

    /// The line under the name of whoever answers.
    pub fn has_rule(self) -> bool {
        matches!(self, Self::Classic | Self::Cards)
    }

    pub fn you(self) -> &'static str {
        if self == Self::Terminal { "> you" } else { "You" }
    }

    /// The user's message, on top of the box it has in Classic.
    pub fn prompt<E: Styled>(self, el: E, p: &OledPalette, mono: &str) -> E {
        match self {
            Self::Classic => el,
            Self::Document => el.bg(CLEAR).border_0().border_l_2().border_color(p.signal).rounded(px(0.)).pl(px(14.)).pr(px(0.)).py(px(2.)),
            Self::Bubbles => {
                let tint = crate::ui::palette::mix(Rgba { a: 1., ..p.bg_2 }, p.signal, if p.is_light { 0.12 } else { 0.2 });
                el.w_auto().min_w_0().max_w(relative(0.82)).border_0().bg(tint).rounded(px(18.)).px(px(16.)).py(px(10.))
            }
            Self::Cards => el.rounded(px(12.)).border_color(p.line_strong).px(px(18.)).py(px(14.)).shadow(shadow(p, 25.)),
            Self::Minimal => el.bg(CLEAR).border_0().rounded(px(0.)).px(px(0.)).py(px(0.)),
            Self::Terminal => el.bg(CLEAR).border_0().rounded(px(0.)).px(px(0.)).py(px(0.)).font_family(mono.to_string()),
        }
    }

    /// An answer, which has no box in Classic.
    pub fn answer<E: Styled>(self, el: E, p: &OledPalette, mono: &str) -> E {
        match self {
            Self::Classic | Self::Document | Self::Minimal => el,
            Self::Bubbles => el.max_w(relative(0.94)).bg(p.bg_1).rounded(px(18.)).px(px(16.)).py(px(12.)),
            Self::Cards => {
                el.bg(p.bg_1).border_1().border_color(p.line_strong).rounded(px(12.)).px(px(18.)).py(px(14.)).shadow(shadow(p, 25.))
            }
            Self::Terminal => el.font_family(mono.to_string()),
        }
    }
}
