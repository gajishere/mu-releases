//! Numbered lists: they continue by themselves in the message box, and their text lines up.

use std::ops::Range;
use std::sync::{Arc, LazyLock};

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, FontFeatures, Pixels, StyleRefinement, div};

/// Every digit equally wide, so "1. " and "2. " end at the same place.
pub fn even_digits() -> FontFeatures {
    static TNUM: LazyLock<Arc<Vec<(String, u32)>>> = LazyLock::new(|| Arc::new(vec![("tnum".into(), 1)]));
    FontFeatures(TNUM.clone())
}

/// Digits of the longest number in `text`'s lists, at least 1.
fn widest(text: &str) -> usize {
    text.lines().filter_map(item).map(|x| x.1.max(1).ilog10() as usize + 1).max().unwrap_or(1)
}

/// The number column of an answer: wide enough for all its numbers, not just the short ones.
pub fn markers(text: &str, font: Pixels) -> StyleRefinement {
    StyleRefinement::default().min_w(font * (1.4 + 0.64 * (widest(text) - 1) as f32)).font_features(even_digits())
}

/// Plain text whose numbered lines get a number column, so long items wrap under their own text.
pub fn aligned(text: &str, font: Pixels) -> AnyElement {
    let count = text.lines().filter(|l| item(l).is_some()).count();
    // A pasted log can have thousands of such lines; it stays one piece of text.
    if !(1..=200).contains(&count) {
        return text.to_string().into_any_element();
    }
    let column = font * (0.64 * widest(text) as f32 + 0.58);
    let mut rows: Vec<AnyElement> = vec![];
    let mut plain: Vec<&str> = vec![];
    let flush = |plain: &mut Vec<&str>, rows: &mut Vec<AnyElement>| {
        if !plain.is_empty() {
            let text = plain.join("\n");
            rows.push(div().w_full().child(if text.is_empty() { " ".into() } else { text }).into_any_element());
            plain.clear();
        }
    };
    for line in text.lines() {
        let Some((indent, _, _, body)) = item(line) else {
            plain.push(line);
            continue;
        };
        flush(&mut plain, &mut rows);
        let marker = div()
            .flex_none()
            .min_w(column)
            .pr(font * 0.3)
            .text_right()
            .font_features(even_digits())
            .child(line[indent..body].trim_end().to_string());
        rows.push(
            div()
                .w_full()
                .flex()
                .items_start()
                .pl(font * (0.28 * indent as f32))
                .child(marker)
                .child(div().flex_1().min_w_0().child(line[body..].to_string()))
                .into_any_element(),
        );
    }
    flush(&mut plain, &mut rows);
    div().w_full().flex().flex_col().children(rows).into_any_element()
}

/// `"  12) buy milk"` -> `(2, 12, ')', 6)`: indent length, number, delimiter, where the text starts.
fn item(line: &str) -> Option<(usize, u32, char, usize)> {
    let rest = line.trim_start_matches([' ', '\t']);
    let indent = line.len() - rest.len();
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    // Nobody numbers a list past 999, but "2026. A good year" is a sentence.
    if !(1..=3).contains(&digits) {
        return None;
    }
    let delim = rest[digits..].chars().next().filter(|c| matches!(c, '.' | ')'))?;
    rest[digits + 1..].starts_with(' ').then_some((indent, rest[..digits].parse().ok()?, delim, indent + digits + 2))
}

/// Call right after a new line was typed at `cursor`. Returns what to replace, with what, and where
/// the cursor goes: the next number, or the end of the list when the item above was left empty.
pub fn after_new_line(text: &str, cursor: usize) -> Option<(Range<usize>, String, usize)> {
    let above = text.get(..cursor)?.strip_suffix('\n')?;
    let start = above.rfind('\n').map_or(0, |i| i + 1);
    let line = &above[start..];
    let (indent, n, delim, body) = item(line)?;
    let after = &text[cursor..];
    let rest_len = after.find('\n').unwrap_or(after.len());
    if line[body..].trim().is_empty() && after[..rest_len].trim().is_empty() {
        return Some((start..cursor, String::new(), start));
    }
    let mut out = format!("{}{}{delim} ", &line[..indent], n + 1);
    let at = cursor + out.len();
    // Items below move up one, as long as they count on from the one above.
    let mut end = cursor;
    let mut next = n + 1;
    for l in after[(rest_len + 1).min(after.len())..].split_inclusive('\n') {
        let Some((i, m, d, b)) = item(l).filter(|x| (x.0, x.1, x.2) == (indent, next, delim)) else { break };
        if end == cursor {
            out.push_str(&after[..rest_len + 1]);
            end += rest_len + 1;
        }
        out.push_str(&format!("{}{}{d} {}", &l[..i], m + 1, &l[b..]));
        end += l.len();
        next += 1;
    }
    Some((cursor..end, out, at))
}

/// Drops a last item that is only its number, left behind when the message is sent.
pub fn without_empty_last(text: &str) -> &str {
    let Some((before, last)) = text.trim_end().rsplit_once('\n') else { return text };
    let above = item(before.rsplit('\n').next().unwrap_or(before));
    let left_over = item(&format!("{last} ")).filter(|x| x.3 > last.len());
    match (above, left_over) {
        (Some(a), Some(b)) if (a.0, a.1 + 1, a.2) == (b.0, b.1, b.2) => before,
        _ => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Types a new line at `|` and shows the result the same way.
    fn typed(s: &str) -> String {
        let at = s.find('|').unwrap();
        let mut t = format!("{}\n{}", &s[..at], &s[at + 1..]);
        let mut cursor = at + 1;
        if let Some((range, new, c)) = after_new_line(&t, cursor) {
            t.replace_range(range, &new);
            cursor = c;
        }
        t.insert(cursor, '|');
        t
    }

    #[test]
    fn numbered_lists_continue_and_end() {
        assert_eq!(typed("1. A|"), "1. A\n2. |");
        assert_eq!(typed("Do this:\n9) é|"), "Do this:\n9) é\n10) |");
        assert_eq!(typed("  1. A|"), "  1. A\n  2. |");
        assert_eq!(typed("1. A\n2. |"), "1. A\n|");
        assert_eq!(typed("1. |\ntext"), "|\ntext");
        assert_eq!(typed("1. A|\n2. B\n3. C"), "1. A\n2. |\n3. B\n4. C");
        assert_eq!(typed("1. A|B\n2. C\n\nend"), "1. A\n2. |B\n3. C\n\nend");
        assert_eq!(typed("1. A|\n5. E"), "1. A\n2. |\n5. E");
        for same in ["hello|", "2026. A year|", "3.5 percent|", "1.A|", "|1. A", "1|. A"] {
            assert_eq!(typed(same), same.replace('|', "\n|"));
        }
    }

    #[test]
    fn the_number_column_fits_the_longest_number() {
        assert_eq!(widest("no list"), 1);
        assert_eq!(widest("1. A\n9. B"), 1);
        assert_eq!(widest("9. A\n10. B\n2026. a year"), 2);
        assert_eq!(widest("  100) A"), 3);
    }

    #[test]
    fn a_number_left_alone_is_not_sent() {
        assert_eq!(without_empty_last("1. A\n2."), "1. A");
        assert_eq!(without_empty_last("1. A\n2. B"), "1. A\n2. B");
        assert_eq!(without_empty_last("2."), "2.");
        assert_eq!(without_empty_last("The answer is\n3."), "The answer is\n3.");
    }
}
