//! LaTeX math in chat messages.
//!
//! `prepare` decides which dollar signs and `\( \[` pairs are math and rewrites them to the one form
//! the Markdown parser knows; `InlineMath` and `BlockMath` typeset those nodes. A formula that is
//! unfinished (still streaming) or that cannot be parsed shows as the source the model wrote.

use std::borrow::Cow;
use std::sync::Arc;

use gpui_kit::component::text::{
    InlineElement, InlineRenderContext, MarkdownNode, MarkdownParseContext, MarkdownPlugin,
    markdown_ast::Node,
};
use gpui_kit::{prelude::*, *};
use ratex_types::math_style::MathStyle;

/// Longest formula that is typeset. The SVG grows with the source: 20,000 characters made 34 MB.
const MAX_SOURCE: usize = 4_000;
/// Deepest `{` nesting that is typeset (the layout recurses).
const MAX_DEPTH: usize = 60;
/// Math next to body text, as KaTeX does it: its letters are smaller than a sans-serif's.
const SCALE: f32 = 1.18;
/// Room around a formula, in em, so slanted glyphs are not cut off at the edge.
const PAD: f64 = 0.06;

/// A typeset formula. Sizes are in em.
struct Formula {
    svg: Arc<[u8]>,
    width: f32,
    height: f32,
    baseline: f32,
}

fn typeset(source: &str, style: MathStyle) -> Option<Formula> {
    let source = source.trim();
    let depth = source.bytes().scan(0usize, |d, b| {
        match b {
            b'{' => *d += 1,
            b'}' => *d = d.saturating_sub(1),
            _ => {}
        }
        Some(*d)
    });
    if source.is_empty() || source.len() > MAX_SOURCE || depth.max()? > MAX_DEPTH {
        return None;
    }
    // A bug in the typesetter must cost one formula, never the app.
    std::panic::catch_unwind(|| {
        let nodes = ratex_parser::parse(source).ok()?;
        let options = ratex_layout::LayoutOptions { style, ..Default::default() };
        let list = ratex_layout::to_display_list(&ratex_layout::layout(&nodes, &options));
        if list.items.is_empty() {
            return None;
        }
        let unit = 40.0;
        let svg = ratex_svg::render_to_svg(
            &list,
            &ratex_svg::SvgOptions {
                font_size: unit,
                padding: PAD * unit,
                embed_glyphs: true,
                ..Default::default()
            },
        );
        Some(Formula {
            svg: svg.into_bytes().into(),
            width: (list.width + 2.0 * PAD) as f32,
            height: (list.height + list.depth + 2.0 * PAD) as f32,
            baseline: (list.height + PAD) as f32,
        })
    })
    .ok()
    .flatten()
}

fn picture(f: &Formula, font_size: Pixels, color: Hsla) -> Svg {
    let em = font_size * SCALE;
    svg().data(&f.svg).flex_none().w(em * f.width).h(em * f.height).text_color(color)
}

/// `$x$` in a sentence, and `$$x$$` where it cannot be a block of its own.
pub struct InlineMath;

impl MarkdownPlugin for InlineMath {
    fn name(&self) -> &str {
        "math-inline"
    }

    fn parse(&self, node: &Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let Node::InlineMath(math) = node else { return None };
        let source = cx.node_source(node)?;
        let style = if source.starts_with("$$") { MathStyle::Display } else { MathStyle::Text };
        // `None` leaves the source as ordinary text.
        let formula = typeset(&math.value, style)?;
        Some(MarkdownNode::new(self.name(), formula).text(source.to_string()).markdown(source.to_string()))
    }

    fn render_inline(
        &self,
        node: &MarkdownNode,
        context: &InlineRenderContext,
        _: &mut Window,
        _: &mut App,
    ) -> Option<InlineElement> {
        let f = node.data::<Formula>()?;
        let size = context.font_size();
        Some(
            InlineElement::new(picture(f, size, context.text_style().color))
                .with_baseline(size * SCALE * f.baseline),
        )
    }
}

/// `$$` on lines of its own.
pub struct BlockMath;

impl MarkdownPlugin for BlockMath {
    fn is_block(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "math-block"
    }

    fn parse(&self, node: &Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let Node::Math(math) = node else { return None };
        let source = cx.node_source(node)?.trim_end().to_string();
        let closed = source.len() > 4 && source.ends_with("$$");
        let formula = closed.then(|| typeset(&math.value, MathStyle::Display)).flatten();
        Some(MarkdownNode::new(self.name(), formula).text(source.clone()).markdown(source))
    }

    fn render(&self, node: &MarkdownNode, window: &mut Window, _: &mut App) -> impl IntoElement {
        let style = window.text_style();
        let size = style.font_size.to_pixels(window.rem_size());
        let Some(f) = node.data::<Option<Formula>>().and_then(Option::as_ref) else {
            return div().w_full().child(SharedString::from(node.as_text().to_string())).into_any_element();
        };
        let start = node.source_range().map_or(0, |r| r.start);
        div()
            .id(("math", start))
            .w_full()
            .overflow_x_scroll()
            .child(
                div()
                    .min_w_full()
                    .flex()
                    .justify_center()
                    .py_1()
                    .child(picture(f, size, style.color)),
            )
            .into_any_element()
    }
}

/// Rewrites `text` so that exactly the math in it reads as math to the Markdown parser: `\( \)` and
/// `\[ \]` become dollar signs, a formula alone on its lines becomes a block, and every other dollar
/// sign (prices, shell variables) is escaped. Code is left as it is.
pub fn prepare(text: &str) -> Cow<'_, str> {
    if !text.contains('$') && !text.contains("\\(") && !text.contains("\\[") {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + 16);
    let mut i = 0;
    // Where the text of the current list item starts; code in it is indented four more than that.
    let mut item = 0;
    let mut code_until = 0;
    while i < text.len() {
        let rest = &text[i..];
        if i == 0 || text.as_bytes()[i - 1] == b'\n' {
            let line = &rest[..rest.find('\n').map_or(rest.len(), |n| n + 1)];
            let body = line.trim_start();
            if let Some(n) = fence_len(rest) {
                out.push_str(&rest[..n]);
                i += n;
                continue;
            }
            let indent = line.len() - line.trim_start_matches(' ').len();
            let after_blank = text[..i].trim_end_matches([' ', '\r']).ends_with("\n\n") || i == 0;
            if !body.is_empty() {
                if indent >= item + 4 && (item == 0 || after_blank || code_until == i) {
                    out.push_str(line);
                    i += line.len();
                    code_until = i;
                    continue;
                }
                if let Some(n) = list_marker(body) {
                    item = indent + n;
                } else if after_blank {
                    item = item.min(indent);
                }
            }
        }
        let c = rest.chars().next().unwrap_or('\0');
        let used = match c {
            '`' => {
                let run = rest.bytes().take_while(|b| *b == b'`').count();
                let span = code_span_end(&rest[run..], run).map_or(run, |n| run + n);
                out.push_str(&rest[..span]);
                span
            }
            '\\' if rest.starts_with("\\(") => inline(rest, "\\(", "\\)", &mut out),
            '\\' if rest.starts_with("\\[") => display(text, i, "\\[", "\\]", &mut out),
            '\\' => {
                let n = 1 + rest[1..].chars().next().map_or(0, char::len_utf8);
                out.push_str(&rest[..n]);
                n
            }
            '$' if rest.starts_with("$$") => display(text, i, "$$", "$$", &mut out),
            '$' => dollar(text, i, &mut out),
            _ => {
                out.push(c);
                c.len_utf8()
            }
        };
        i += used;
    }
    Cow::Owned(out)
}

/// Width of the list marker (`- `, `12. `) that `line` starts with, if it does.
fn list_marker(line: &str) -> Option<usize> {
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let mark = match line.as_bytes().get(digits)? {
        b'-' | b'*' | b'+' if digits == 0 => 1,
        b'.' | b')' if (1..=9).contains(&digits) => digits + 1,
        _ => return None,
    };
    let spaces = line[mark..].bytes().take_while(|b| *b == b' ').count();
    match spaces {
        0 => None,
        1..=4 => Some(mark + spaces),
        _ => Some(mark + 1),
    }
}

/// Length of the fenced code block that starts at `rest`, if one does.
fn fence_len(rest: &str) -> Option<usize> {
    let run_of = |line: &str| {
        let t = line.trim();
        let mark = t.bytes().next().filter(|b| matches!(b, b'`' | b'~'))?;
        let n = t.bytes().take_while(|b| *b == mark).count();
        (n >= 3).then_some((mark, n, t.len() == n))
    };
    let mut lines = rest.split_inclusive('\n');
    let first = lines.next()?;
    let (mark, open, _) = run_of(first)?;
    let mut len = first.len();
    for line in lines {
        len += line.len();
        if matches!(run_of(line), Some((m, n, true)) if m == mark && n >= open) {
            break;
        }
    }
    Some(len)
}

/// End of a code span opened by `run` backticks, counted from just after them.
fn code_span_end(rest: &str, run: usize) -> Option<usize> {
    let bytes = rest.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let n = bytes[i..].iter().take_while(|b| **b == b'`').count();
            i += n;
            if n == run {
                return Some(i);
            }
        } else {
            i += 1;
        }
    }
    None
}

/// Text between `open` (at the start of `rest`) and the next unescaped `close` in the same
/// paragraph: LaTeX itself allows no blank line in a formula.
fn between<'a>(rest: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let body = &rest[open.len()..];
    let bytes = body.as_bytes();
    let mut i = 0;
    // Longer ones are not typeset anyway, and the limit keeps many unclosed openers cheap.
    while i < bytes.len().min(MAX_SOURCE) {
        if body[i..].starts_with(close) {
            return Some(&body[..i]).filter(|b| !b.trim().is_empty());
        }
        match bytes[i] {
            b'\n' => {
                let next = body[i + 1..].split('\n').next().unwrap_or("");
                if next.trim().is_empty() && body[i + 1..].contains('\n') {
                    return None;
                }
                i += 1;
            }
            b'\\' => i += 1 + body[i + 1..].chars().next().map_or(0, char::len_utf8),
            _ => i += body[i..].chars().next().map_or(1, char::len_utf8),
        }
    }
    None
}

fn inline(rest: &str, open: &str, close: &str, out: &mut String) -> usize {
    match between(rest, open, close) {
        Some(body) => {
            out.push('$');
            out.push_str(body.trim());
            out.push('$');
            open.len() + body.len() + close.len()
        }
        None => escape(open, out),
    }
}

/// Writes a delimiter that opens nothing so that it shows as typed.
fn escape(open: &str, out: &mut String) -> usize {
    for c in open.chars() {
        out.push('\\');
        out.push(c);
    }
    open.len()
}

fn display(text: &str, at: usize, open: &str, close: &str, out: &mut String) -> usize {
    let rest = &text[at..];
    let indent = &text[text[..at].rfind('\n').map_or(0, |n| n + 1)..at];
    let starts_line = indent.trim().is_empty();
    let Some(body) = between(rest, open, close) else {
        // Still being written: open the block, which shows its source until it is closed. With a
        // blank line after it, it never will be.
        let unfinished = starts_line && !rest.contains("\n\n") && rest.len() > open.len();
        if unfinished {
            out.push_str("$$\n");
            out.push_str(indent);
            let first = rest[open.len()..].trim_start_matches(' ');
            let first = first.strip_prefix('\n').map_or(first, |f| f.strip_prefix(indent).unwrap_or(f));
            out.push_str(first);
            return rest.len();
        }
        return escape(open, out);
    };
    let used = open.len() + body.len() + close.len();
    let after = rest[used..].split('\n').next().unwrap_or("");
    if starts_line && after.trim().is_empty() {
        out.push_str("$$\n");
        for line in body.trim().lines() {
            out.push_str(indent);
            out.push_str(line.trim_start());
            out.push('\n');
        }
        out.push_str(indent);
        out.push_str("$$");
    } else if open == "\\[" && !body.contains(['\\', '^', '_', '=']) {
        // `\[1\]` in a sentence is an escaped bracket, not a formula.
        out.push_str(open);
        return open.len();
    } else {
        out.push_str("$$");
        out.push_str(body);
        out.push_str("$$");
    }
    used
}

/// One `$`: the start of inline math, or a plain dollar sign.
fn dollar(text: &str, at: usize, out: &mut String) -> usize {
    let rest = &text[at..];
    let glued = text[..at].chars().next_back().is_some_and(char::is_alphanumeric);
    let body = between(rest, "$", "$").filter(|b| {
        let next = rest[b.len() + 2..].chars().next();
        !glued
            && !b.starts_with(char::is_whitespace)
            && !b.ends_with(char::is_whitespace)
            && !next.is_some_and(|c| c.is_alphanumeric() || c == '$')
            && !reads_like_prices(b)
    });
    if let Some(body) = body {
        out.push_str(&rest[..body.len() + 2]);
        return body.len() + 2;
    }
    // A backslash would break a bare link that contains a dollar sign.
    let word = text[..at].rfind(char::is_whitespace).map_or(0, |n| n + 1);
    if !text[word..at].contains("://") {
        out.push('\\');
    }
    out.push('$');
    1
}

/// "5 (cheap) and US" between two dollar signs: words after a number, and nothing mathematical.
fn reads_like_prices(body: &str) -> bool {
    body.starts_with(|c: char| c.is_ascii_digit())
        && body.contains(' ')
        && !body.contains(['\\', '^', '_', '=', '+', '<', '>'])
}

#[cfg(test)]
mod tests {
    // Not a glob: gpui's own `test` macro would replace `#[test]`.
    use super::{prepare, typeset, Cow, MathStyle, MAX_SOURCE};

    #[test]
    fn other_delimiters_become_dollars_and_lone_formulas_become_blocks() {
        for (from, to) in [
            (r"so \(x^2\) is", "so $x^2$ is"),
            (r"so \( x^2 \) is", "so $x^2$ is"),
            (r"\[ a = b \]", "$$\na = b\n$$"),
            ("\\[\na = b\n\\]\nthen", "$$\na = b\n$$\nthen"),
            ("$$E = mc^2$$", "$$\nE = mc^2\n$$"),
            ("$$\nx\n$$", "$$\nx\n$$"),
            ("1. do\n   $$x$$\n2. go", "1. do\n   $$\n   x\n   $$\n2. go"),
            ("- $$x^2$$ next", "- $$x^2$$ next"),
            ("> \\[\n> x_1\n> \\]", "> $$\n> x_1\n> $$"),
            ("$x$ and $y$.", "$x$ and $y$."),
            ("$2 + 3$", "$2 + 3$"),
        ] {
            assert_eq!(prepare(from), to, "{from}");
        }
    }

    #[test]
    fn prices_variables_and_brackets_stay_text() {
        for (from, to) in [
            ("spent $5 and $10 today", r"spent \$5 and \$10 today"),
            ("$5/$10 or $20K-$30K", r"\$5/\$10 or \$20K-\$30K"),
            ("$5 (cheap) and US$ now", r"\$5 (cheap) and US\$ now"),
            ("$5, so $x+1$ holds", r"\$5, so $x+1$ holds"),
            ("$HOME and $PATH", r"\$HOME and \$PATH"),
            (r"already \$5", r"already \$5"),
            (r"see \[1\] there", r"see \[1\] there"),
            ("https://a.b/?q=$x ok", "https://a.b/?q=$x ok"),
        ] {
            assert_eq!(prepare(from), to, "{from}");
        }
    }

    #[test]
    fn code_is_untouched() {
        for text in [
            "run `echo $A $B` and ``a ` $x$``",
            "~~~sh\necho $A\n$$x$$\n~~~\n",
            "```\n\\[ x \\] $5\n```",
            "Run:\n\n    echo $HOME\n",
            "- Run:\n\n      echo $HOME\n      echo $USER\n",
            "1. a\n\nThen:\n\n    echo $HOME\n",
        ] {
            assert_eq!(prepare(text), text);
        }
        assert!(matches!(prepare("no math"), Cow::Borrowed(_)));
    }

    #[test]
    fn unfinished_math_never_swallows_the_message() {
        assert_eq!(prepare("so $x^2 +"), r"so \$x^2 +");
        assert_eq!(prepare(r"so \(x^2"), r"so \\\(x^2");
        assert_eq!(prepare("\\[\na = "), "$$\na = ");
        assert_eq!(prepare("$$a"), "$$\na");
        assert_eq!(prepare("$$\na\n\nLater text"), "\\$\\$\na\n\nLater text");
        // Every prefix of a message is safe, whatever character it stops at.
        let text = "é $a_1$ \\(b\\) \\[ \\frac{1}{2} \\] $$\nx\n$$ `$c$` \\";
        for n in (0..=text.len()).filter(|n| text.is_char_boundary(*n)) {
            prepare(&text[..n]);
        }
    }

    #[test]
    fn formulas_are_typeset_and_bad_ones_are_not() {
        let f = typeset(r"\frac{-b \pm \sqrt{b^2-4ac}}{2a}", MathStyle::Display).unwrap();
        assert!(f.width > 2.0 && f.height > 1.5 && f.baseline < f.height);
        assert!(!String::from_utf8_lossy(&f.svg).contains("<text"), "glyphs are outlines, not fonts");
        assert!(typeset(r"\begin{pmatrix}1&2\\3&4\end{pmatrix}", MathStyle::Display).is_some());
        let inline = typeset(r"\frac12", MathStyle::Text).unwrap();
        assert!(inline.height < typeset(r"\frac12", MathStyle::Display).unwrap().height);
        for bad in ["", r"\frac{1", r"\nosuchcommand x", "{", r"\left( x"] {
            assert!(typeset(bad, MathStyle::Text).is_none(), "{bad}");
        }
    }

    #[test]
    fn hostile_formulas_fit_a_small_stack() {
        let bad = [
            "x".repeat(MAX_SOURCE + 1),
            format!("{}x{}", "{".repeat(1900), "}".repeat(1900)),
            format!("{}x{}", r"\sqrt{".repeat(500), "}".repeat(500)),
            format!("{}x", r"\sqrt".repeat(700)),
            format!("{}x{}", r"\left(".repeat(280), r"\right)".repeat(280)),
            format!("{}x", "x^".repeat(1900)),
            r"\def\a{\a\a}\a".to_string(),
        ];
        std::thread::Builder::new()
            .stack_size(1024 * 1024)
            .spawn(move || bad.iter().for_each(|b| drop(typeset(b, MathStyle::Display))))
            .unwrap()
            .join()
            .unwrap();
    }
}
