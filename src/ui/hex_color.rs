//! Colors typed as six hex digits, and what to say about the ones that are not.

use gpui_kit::{Rgba, rgb};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RgbColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl RgbColor {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    pub const fn from_u32(raw: u32) -> Self {
        Self {
            r: ((raw >> 16) & 0xFF) as u8,
            g: ((raw >> 8) & 0xFF) as u8,
            b: (raw & 0xFF) as u8,
        }
    }

    pub const fn to_u32(self) -> u32 {
        ((self.r as u32) << 16) | ((self.g as u32) << 8) | (self.b as u32)
    }

    pub fn to_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }

    pub fn to_rgba(self) -> Rgba {
        rgb(self.to_u32())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HexParseError {
    Empty,
    ExtraHash,
    InvalidChars,
    Incomplete(usize),
    TooLong(usize),
}

impl HexParseError {
    pub fn message(self) -> String {
        match self {
            HexParseError::Empty => {
                "Enter 6 hex digits (for example #F75275). Preview keeps the last valid color."
                    .into()
            }
            HexParseError::ExtraHash => {
                "Use at most one leading #. Preview keeps the last valid color.".into()
            }
            HexParseError::InvalidChars => {
                "Use only 0-9 and A-F hex digits. Preview keeps the last valid color.".into()
            }
            HexParseError::Incomplete(n) => {
                format!("Need 6 hex digits ({n}/6). Preview keeps the last valid color.")
            }
            HexParseError::TooLong(n) => {
                format!("Use exactly 6 hex digits (got {n}). Preview keeps the last valid color.")
            }
        }
    }
}

/// Strictly parses a 6-digit ASCII RGB hex color with at most one optional leading `#`.
pub fn parse_strict_hex_rgb(input: &str) -> Result<RgbColor, HexParseError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(HexParseError::Empty);
    }
    let digits = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if digits.starts_with('#') {
        return Err(HexParseError::ExtraHash);
    }
    if digits.is_empty() {
        return Err(HexParseError::Incomplete(0));
    }
    if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(HexParseError::InvalidChars);
    }
    if digits.len() < 6 {
        return Err(HexParseError::Incomplete(digits.len()));
    }
    if digits.len() > 6 {
        return Err(HexParseError::TooLong(digits.len()));
    }
    let r = u8::from_str_radix(&digits[0..2], 16).map_err(|_| HexParseError::InvalidChars)?;
    let g = u8::from_str_radix(&digits[2..4], 16).map_err(|_| HexParseError::InvalidChars)?;
    let b = u8::from_str_radix(&digits[4..6], 16).map_err(|_| HexParseError::InvalidChars)?;
    Ok(RgbColor::new(r, g, b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::palette::{ACCENT_PRESETS, WCAG_AA_NORMAL_TEXT, best_contrast_ink, wcag_contrast};

    #[test]
    fn strict_hex_parser_accepts_valid_and_normalizes() {
        let a = parse_strict_hex_rgb("#f75275").expect("lowercase with #");
        assert_eq!(a, RgbColor::new(0xF7, 0x52, 0x75));
        assert_eq!(a.to_hex(), "#F75275");

        let b = parse_strict_hex_rgb("  3b82f6  ").expect("without # with spaces");
        assert_eq!(b, RgbColor::new(0x3B, 0x82, 0xF6));
        assert_eq!(b.to_hex(), "#3B82F6");

        let black = parse_strict_hex_rgb("#000000").expect("pure black");
        assert_eq!(black.to_hex(), "#000000");

        let white = parse_strict_hex_rgb("ffffff").expect("pure white");
        assert_eq!(white.to_hex(), "#FFFFFF");
    }

    #[test]
    fn strict_hex_parser_rejects_invalid_and_incomplete_inputs() {
        assert_eq!(parse_strict_hex_rgb(""), Err(HexParseError::Empty));
        assert_eq!(parse_strict_hex_rgb("   "), Err(HexParseError::Empty));
        assert_eq!(parse_strict_hex_rgb("#"), Err(HexParseError::Incomplete(0)));
        assert_eq!(
            parse_strict_hex_rgb("##F75275"),
            Err(HexParseError::ExtraHash)
        );
        assert_eq!(
            parse_strict_hex_rgb("#F75"),
            Err(HexParseError::Incomplete(3))
        );
        assert_eq!(
            parse_strict_hex_rgb("#F752750"),
            Err(HexParseError::TooLong(7))
        );
        assert_eq!(
            parse_strict_hex_rgb("#F7527G"),
            Err(HexParseError::InvalidChars)
        );
        assert_eq!(
            parse_strict_hex_rgb("+12345"),
            Err(HexParseError::InvalidChars)
        );
        assert_eq!(
            parse_strict_hex_rgb("#12345 "),
            Err(HexParseError::Incomplete(5))
        );
        assert_eq!(
            parse_strict_hex_rgb("#12 456"),
            Err(HexParseError::InvalidChars)
        );
    }

    #[test]
    fn best_contrast_ink_uses_black_fallback_on_mid_grays_and_always_meets_wcag_aa() {
        let mid_gray = rgb(0x777777);
        assert!(
            wcag_contrast(rgb(0x161618), mid_gray) < WCAG_AA_NORMAL_TEXT,
            "#161618 dips below 4.5:1 on #777777"
        );
        assert!(
            wcag_contrast(rgb(0xFFFFFF), mid_gray) < WCAG_AA_NORMAL_TEXT,
            "#FFFFFF dips below 4.5:1 on #777777"
        );
        let ink = best_contrast_ink(mid_gray);
        assert_eq!(ink, rgb(0x000000));
        assert!(
            wcag_contrast(ink, mid_gray) >= WCAG_AA_NORMAL_TEXT,
            "black fallback on #777777 must meet 4.5:1, got {}",
            wcag_contrast(ink, mid_gray)
        );

        // Dark surfaces choose white; light surfaces choose #161618
        assert_eq!(best_contrast_ink(rgb(0x000000)), rgb(0xFFFFFF));
        assert_eq!(best_contrast_ink(rgb(0x18181B)), rgb(0xFFFFFF));
        assert_eq!(best_contrast_ink(rgb(0xFFFFFF)), rgb(0x161618));
        assert_eq!(best_contrast_ink(rgb(0xF3F2EE)), rgb(0x161618));

        // Every grayscale value 0..=255 and every accent preset achieves >= 4.5:1
        for v in 0u8..=255 {
            let c = RgbColor::new(v, v, v).to_rgba();
            let chosen = best_contrast_ink(c);
            let ratio = wcag_contrast(chosen, c);
            assert!(
                ratio >= WCAG_AA_NORMAL_TEXT,
                "gray #{v:02X}{v:02X}{v:02X} ink contrast {ratio:.2}:1 < 4.5:1"
            );
        }
        for (name, hex) in ACCENT_PRESETS {
            let c = parse_strict_hex_rgb(hex).unwrap().to_rgba();
            let chosen = best_contrast_ink(c);
            let ratio = wcag_contrast(chosen, c);
            assert!(
                ratio >= WCAG_AA_NORMAL_TEXT,
                "preset {name} ({hex}) ink contrast {ratio:.2}:1 < 4.5:1"
            );
        }
    }
}
