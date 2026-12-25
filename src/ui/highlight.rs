use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use gpui_kit::{Rgba, SharedString};

use crate::ui::palette::OledPalette;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    Plain,
    Keyword,
    Type,
    StringLit,
    Number,
    Comment,
    Macro,
    Attribute,
    Lifetime,
    Punct,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Token<'a> {
    pub kind: TokenKind,
    pub text: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedSpan {
    pub kind: TokenKind,
    pub range: Range<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedLine {
    pub text: SharedString,
    pub spans: Vec<CachedSpan>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LanguageKind {
    Rust,
    GenericSlash,
    GenericHash,
    Shell,
    Plain,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LexerState {
    #[default]
    Normal,
    InBlockComment {
        depth: usize,
    },
    InString {
        quote: u8,
        escape: bool,
    },
    InRustRawString {
        hashes: usize,
    },
    InTripleString {
        quote: u8,
        escape: bool,
    },
}

const RUST_KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "else", "enum", "extern",
    "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub",
    "ref", "return", "self", "static", "struct", "super", "trait", "true", "type", "unsafe", "use",
    "where", "while",
];

const RUST_PRIMITIVE_TYPES: &[&str] = &[
    "bool", "char", "f32", "f64", "i8", "i16", "i32", "i64", "i128", "isize", "str", "u8", "u16",
    "u32", "u64", "u128", "usize", "Self",
];

/// Classify a fenced code block's info string into a highlighting mode.
/// Unknown or missing languages map to `LanguageKind::Plain`.
pub fn classify_language(lang: &str) -> LanguageKind {
    let token = lang
        .trim()
        .split(|c: char| c.is_whitespace() || c == ',')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();

    match token.as_str() {
        "rs" | "rust" => LanguageKind::Rust,
        "js" | "javascript" | "jsx" | "mjs" | "cjs" | "ts" | "typescript" | "tsx" | "mts"
        | "cts" | "go" | "golang" | "json" | "jsonc" | "c" | "h" | "cpp" | "c++" | "cc" | "cxx"
        | "hpp" | "java" => LanguageKind::GenericSlash,
        "python" | "py" | "toml" => LanguageKind::GenericHash,
        "bash" | "sh" | "shell" | "zsh" => LanguageKind::Shell,
        _ => LanguageKind::Plain,
    }
}

/// Map a syntax token kind to dedicated syntax colors in `OledPalette` so highlighting
/// stays readable (>= 4.5:1) across all four surface themes and visually distinct from diffs.
pub fn token_color(kind: TokenKind, p: &OledPalette) -> Rgba {
    match kind {
        TokenKind::Keyword => p.syn_keyword,
        TokenKind::Type => p.syn_type,
        TokenKind::StringLit => p.syn_string,
        TokenKind::Number => p.syn_number,
        TokenKind::Comment => p.syn_comment,
        TokenKind::Macro => p.syn_macro,
        TokenKind::Attribute => p.syn_macro,
        TokenKind::Lifetime => p.syn_number,
        TokenKind::Plain => p.ink_1,
        TokenKind::Punct => p.ink_2,
    }
}

#[inline]
fn next_char_len(s: &str, i: usize) -> usize {
    s[i..].chars().next().map_or(1, char::len_utf8)
}

#[inline]
fn advance_escape(line: &str, i: usize) -> usize {
    let len = line.len();
    if i + 1 < len {
        let after_slash = i + 1;
        after_slash + next_char_len(line, after_slash)
    } else {
        len
    }
}

fn scan_block_comment(
    line: &str,
    mut i: usize,
    mut depth: usize,
    nested: bool,
) -> (usize, LexerState) {
    let bytes = line.as_bytes();
    let len = bytes.len();
    while i < len {
        if nested && i + 1 < len && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            depth += 1;
            i += 2;
        } else if i + 1 < len && bytes[i] == b'*' && bytes[i + 1] == b'/' {
            depth -= 1;
            i += 2;
            if depth == 0 {
                return (i, LexerState::Normal);
            }
        } else {
            i += next_char_len(line, i);
        }
    }
    (len, LexerState::InBlockComment { depth })
}

fn scan_rust_raw_string(line: &str, mut i: usize, hashes: usize) -> (usize, LexerState) {
    let bytes = line.as_bytes();
    let len = bytes.len();
    while i < len {
        if bytes[i] == b'"' {
            let mut h = 0;
            while h < hashes && i + 1 + h < len && bytes[i + 1 + h] == b'#' {
                h += 1;
            }
            if h == hashes {
                return (i + 1 + hashes, LexerState::Normal);
            }
            i += 1;
        } else {
            i += next_char_len(line, i);
        }
    }
    (len, LexerState::InRustRawString { hashes })
}

fn scan_multiline_string(
    line: &str,
    mut i: usize,
    quote: u8,
    escape: bool,
) -> (usize, LexerState) {
    let bytes = line.as_bytes();
    let len = bytes.len();
    while i < len {
        if escape && bytes[i] == b'\\' {
            i = advance_escape(line, i);
        } else if bytes[i] == quote {
            return (i + 1, LexerState::Normal);
        } else {
            i += next_char_len(line, i);
        }
    }
    (len, LexerState::InString { quote, escape })
}

fn scan_triple_string(
    line: &str,
    mut i: usize,
    quote: u8,
    escape: bool,
) -> (usize, LexerState) {
    let bytes = line.as_bytes();
    let len = bytes.len();
    while i < len {
        if escape && bytes[i] == b'\\' {
            i = advance_escape(line, i);
        } else if i + 2 < len
            && bytes[i] == quote
            && bytes[i + 1] == quote
            && bytes[i + 2] == quote
        {
            return (i + 3, LexerState::Normal);
        } else {
            i += next_char_len(line, i);
        }
    }
    (len, LexerState::InTripleString { quote, escape })
}

fn scan_single_line_string(line: &str, mut i: usize, quote: u8, escape: bool) -> usize {
    let bytes = line.as_bytes();
    let len = bytes.len();
    while i < len {
        if escape && bytes[i] == b'\\' {
            i = advance_escape(line, i);
        } else if bytes[i] == quote {
            return i + 1;
        } else {
            i += next_char_len(line, i);
        }
    }
    len
}

fn scan_number(bytes: &[u8], start: usize) -> usize {
    let len = bytes.len();
    let mut i = start;

    // Hex / octal / binary integer literal (e.g. 0xff_u8, 0b1010, 0o755)
    if bytes[i] == b'0'
        && i + 1 < len
        && matches!(bytes[i + 1], b'x' | b'X' | b'o' | b'O' | b'b' | b'B')
    {
        i += 2;
        while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
            i += 1;
        }
        return i;
    }

    // Integer part
    while i < len && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
        i += 1;
    }

    // Fractional part: only consume `.` when followed by a digit (avoids `1..10` and `0.abs()`)
    if i + 1 < len && bytes[i] == b'.' && bytes[i + 1].is_ascii_digit() {
        i += 1;
        while i < len && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
            i += 1;
        }
    }

    // Scientific notation exponent: `e`/`E` followed by optional `+`/`-` and digits
    if i < len && (bytes[i] == b'e' || bytes[i] == b'E') {
        let mut j = i + 1;
        if j < len && (bytes[j] == b'+' || bytes[j] == b'-') {
            j += 1;
        }
        let exp_digits_start = j;
        while j < len && (bytes[j].is_ascii_digit() || bytes[j] == b'_') {
            j += 1;
        }
        if j > exp_digits_start && bytes[exp_digits_start..j].iter().any(u8::is_ascii_digit) {
            i = j;
        }
    }

    // Optional numeric type suffix (e.g. `u32`, `f64`, `usize`)
    while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
        i += 1;
    }

    i
}

/// Try to match a Rust char literal starting at `bytes[start] == b'\''`.
/// Returns the byte index immediately after the closing `'` if valid.
fn try_match_rust_char_literal(line: &str, start: usize) -> Option<usize> {
    let bytes = line.as_bytes();
    let len = bytes.len();
    if start + 2 >= len || bytes[start] != b'\'' {
        return None;
    }
    let inner = start + 1;
    if bytes[inner] == b'\\' {
        // Escaped char literal: '\n', '\'', '\\', '\x7f', '\u{1F600}', etc.
        let esc = inner + 1;
        if esc >= len {
            return None;
        }
        if bytes[esc] == b'u' && esc + 1 < len && bytes[esc + 1] == b'{' {
            let mut j = esc + 2;
            let hex_start = j;
            while j < len && (bytes[j].is_ascii_hexdigit() || bytes[j] == b'_') {
                j += 1;
            }
            if j > hex_start && j + 1 < len && bytes[j] == b'}' && bytes[j + 1] == b'\'' {
                return Some(j + 2);
            }
            return None;
        }
        if bytes[esc] == b'x' {
            let mut j = esc + 1;
            while j < len && j < esc + 3 && bytes[j].is_ascii_hexdigit() {
                j += 1;
            }
            if j == esc + 3 && j < len && bytes[j] == b'\'' {
                return Some(j + 1);
            }
            return None;
        }
        let ch_len = next_char_len(line, esc);
        let close = esc + ch_len;
        if close < len && bytes[close] == b'\'' {
            return Some(close + 1);
        }
        return None;
    }

    // Single non-quote UTF-8 scalar char: 'a', ' ', '{', 'é', '😀'
    if bytes[inner] == b'\'' {
        return None;
    }
    let ch_len = next_char_len(line, inner);
    let close = inner + ch_len;
    if close < len && bytes[close] == b'\'' {
        Some(close + 1)
    } else {
        None
    }
}

/// Check for a Rust raw string prefix (`r"`, `r#"`, `br"`, `br#"`, `cr"`, `cr#"`).
/// Returns `(content_start, hash_count)` if matched.
fn match_rust_raw_string_prefix(bytes: &[u8], start: usize) -> Option<(usize, usize)> {
    let len = bytes.len();
    let r_pos = if bytes[start] == b'r' {
        start
    } else if (bytes[start] == b'b' || bytes[start] == b'c')
        && start + 1 < len
        && bytes[start + 1] == b'r'
    {
        start + 1
    } else {
        return None;
    };

    let mut j = r_pos + 1;
    let mut hashes = 0;
    while j < len && bytes[j] == b'#' {
        hashes += 1;
        j += 1;
    }
    if j < len && bytes[j] == b'"' {
        Some((j + 1, hashes))
    } else {
        None
    }
}

/// Scoped, zero-dependency Rust line tokenizer with carried multi-line state.
/// Concatenating all returned token slices reproduces `line` verbatim.
pub fn tokenize_rust_line_with_state<'a>(line: &'a str, state: &mut LexerState) -> Vec<Token<'a>> {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut out = Vec::new();

    match *state {
        LexerState::Normal => {}
        LexerState::InBlockComment { depth } => {
            let (end, next_state) = scan_block_comment(line, 0, depth, true);
            if end > 0 {
                out.push(Token {
                    kind: TokenKind::Comment,
                    text: &line[..end],
                });
            }
            *state = next_state;
            i = end;
        }
        LexerState::InRustRawString { hashes } => {
            let (end, next_state) = scan_rust_raw_string(line, 0, hashes);
            if end > 0 {
                out.push(Token {
                    kind: TokenKind::StringLit,
                    text: &line[..end],
                });
            }
            *state = next_state;
            i = end;
        }
        LexerState::InString { quote, escape } => {
            let (end, next_state) = scan_multiline_string(line, 0, quote, escape);
            if end > 0 {
                out.push(Token {
                    kind: TokenKind::StringLit,
                    text: &line[..end],
                });
            }
            *state = next_state;
            i = end;
        }
        LexerState::InTripleString { .. } => {
            *state = LexerState::Normal;
        }
    }

    while i < len {
        // Line comment
        if i + 1 < len && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            out.push(Token {
                kind: TokenKind::Comment,
                text: &line[i..],
            });
            break;
        }

        // Block comment (nested in Rust)
        if i + 1 < len && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            let start = i;
            let (end, next_state) = scan_block_comment(line, i + 2, 1, true);
            out.push(Token {
                kind: TokenKind::Comment,
                text: &line[start..end],
            });
            *state = next_state;
            i = end;
            continue;
        }

        // Attribute: #[...] or #![...]
        if bytes[i] == b'#'
            && ((i + 1 < len && bytes[i + 1] == b'[')
                || (i + 2 < len && bytes[i + 1] == b'!' && bytes[i + 2] == b'['))
        {
            let start = i;
            i += if bytes[i + 1] == b'!' { 3 } else { 2 };
            while i < len && bytes[i] != b']' {
                i += next_char_len(line, i);
            }
            if i < len {
                i += 1;
            }
            out.push(Token {
                kind: TokenKind::Attribute,
                text: &line[start..i],
            });
            continue;
        }

        // Raw string literal: r"...", r#"..."#, br#"..."#, cr#"..."#
        if let Some((content_start, hashes)) = match_rust_raw_string_prefix(bytes, i) {
            let start = i;
            let (end, next_state) = scan_rust_raw_string(line, content_start, hashes);
            out.push(Token {
                kind: TokenKind::StringLit,
                text: &line[start..end],
            });
            *state = next_state;
            i = end;
            continue;
        }

        // Byte or C double-quoted string literal: b"...", c"..."
        if (bytes[i] == b'b' || bytes[i] == b'c') && i + 1 < len && bytes[i + 1] == b'"' {
            let start = i;
            let (end, next_state) = scan_multiline_string(line, i + 2, b'"', true);
            out.push(Token {
                kind: TokenKind::StringLit,
                text: &line[start..end],
            });
            *state = next_state;
            i = end;
            continue;
        }

        // Double-quoted string literal (can span multiple lines in Rust)
        if bytes[i] == b'"' {
            let start = i;
            let (end, next_state) = scan_multiline_string(line, i + 1, b'"', true);
            out.push(Token {
                kind: TokenKind::StringLit,
                text: &line[start..end],
            });
            *state = next_state;
            i = end;
            continue;
        }

        // Char literal or lifetime
        if bytes[i] == b'\'' {
            if let Some(end) = try_match_rust_char_literal(line, i) {
                out.push(Token {
                    kind: TokenKind::StringLit,
                    text: &line[i..end],
                });
                i = end;
                continue;
            }
            let start = i;
            i += 1;
            if i < len && (bytes[i].is_ascii_alphabetic() || bytes[i] == b'_') {
                while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                out.push(Token {
                    kind: TokenKind::Lifetime,
                    text: &line[start..i],
                });
            } else {
                out.push(Token {
                    kind: TokenKind::Punct,
                    text: &line[start..i],
                });
            }
            continue;
        }

        // Numeric literal
        if bytes[i].is_ascii_digit() {
            let start = i;
            i = scan_number(bytes, i);
            out.push(Token {
                kind: TokenKind::Number,
                text: &line[start..i],
            });
            continue;
        }

        // Identifier / keyword / type / macro
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let start = i;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            if i < len && bytes[i] == b'!' && !(i + 1 < len && bytes[i + 1] == b'=') {
                i += 1;
                out.push(Token {
                    kind: TokenKind::Macro,
                    text: &line[start..i],
                });
                continue;
            }
            let word = &line[start..i];
            let kind = if RUST_KEYWORDS.contains(&word) {
                TokenKind::Keyword
            } else if RUST_PRIMITIVE_TYPES.contains(&word)
                || word.chars().next().is_some_and(|c| c.is_ascii_uppercase())
            {
                TokenKind::Type
            } else {
                TokenKind::Plain
            };
            out.push(Token { kind, text: word });
            continue;
        }

        // Whitespace
        if bytes[i].is_ascii_whitespace() {
            let start = i;
            while i < len && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            out.push(Token {
                kind: TokenKind::Plain,
                text: &line[start..i],
            });
            continue;
        }

        // Punctuation / symbols (advance by one UTF-8 char)
        let ch_len = next_char_len(line, i);
        out.push(Token {
            kind: TokenKind::Punct,
            text: &line[i..i + ch_len],
        });
        i += ch_len;
    }

    out
}

/// Tokenize a single Rust line starting from `LexerState::Normal`.
#[cfg(test)]
pub fn tokenize_rust_line(line: &str) -> Vec<Token<'_>> {
    let mut state = LexerState::Normal;
    tokenize_rust_line_with_state(line, &mut state)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GenericMode {
    Slash,
    Hash,
    Shell,
}

fn tokenize_generic_line_with_state<'a>(
    line: &'a str,
    mode: GenericMode,
    state: &mut LexerState,
) -> Vec<Token<'a>> {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut plain_start: Option<usize> = None;
    let mut out: Vec<Token<'a>> = Vec::new();

    let flush_plain = |out: &mut Vec<Token<'a>>, plain_start: &mut Option<usize>, end: usize| {
        if let Some(start) = plain_start.take()
            && start < end
        {
            out.push(Token {
                kind: TokenKind::Plain,
                text: &line[start..end],
            });
        }
    };

    match *state {
        LexerState::Normal => {}
        LexerState::InBlockComment { depth } => {
            let (end, next_state) = scan_block_comment(line, 0, depth, false);
            if end > 0 {
                out.push(Token {
                    kind: TokenKind::Comment,
                    text: &line[..end],
                });
            }
            *state = next_state;
            i = end;
        }
        LexerState::InString { quote, escape } => {
            let (end, next_state) = scan_multiline_string(line, 0, quote, escape);
            if end > 0 {
                out.push(Token {
                    kind: TokenKind::StringLit,
                    text: &line[..end],
                });
            }
            *state = next_state;
            i = end;
        }
        LexerState::InTripleString { quote, escape } => {
            let (end, next_state) = scan_triple_string(line, 0, quote, escape);
            if end > 0 {
                out.push(Token {
                    kind: TokenKind::StringLit,
                    text: &line[..end],
                });
            }
            *state = next_state;
            i = end;
        }
        LexerState::InRustRawString { .. } => {
            *state = LexerState::Normal;
        }
    }

    while i < len {
        // Line comment
        let is_line_comment = match mode {
            GenericMode::Slash => i + 1 < len && bytes[i] == b'/' && bytes[i + 1] == b'/',
            GenericMode::Hash => bytes[i] == b'#',
            GenericMode::Shell => {
                bytes[i] == b'#' && (i == 0 || bytes[i - 1].is_ascii_whitespace())
            }
        };
        if is_line_comment {
            flush_plain(&mut out, &mut plain_start, i);
            out.push(Token {
                kind: TokenKind::Comment,
                text: &line[i..],
            });
            break;
        }

        // Block comment (`/* ... */`, `/** ... */`) in slash-comment languages
        if mode == GenericMode::Slash && i + 1 < len && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            flush_plain(&mut out, &mut plain_start, i);
            let start = i;
            let (end, next_state) = scan_block_comment(line, i + 2, 1, false);
            out.push(Token {
                kind: TokenKind::Comment,
                text: &line[start..end],
            });
            *state = next_state;
            i = end;
            continue;
        }

        // Python / TOML triple-quoted strings: """...""" or '''...'''
        if mode == GenericMode::Hash
            && (bytes[i] == b'"' || bytes[i] == b'\'')
            && i + 2 < len
            && bytes[i + 1] == bytes[i]
            && bytes[i + 2] == bytes[i]
        {
            flush_plain(&mut out, &mut plain_start, i);
            let quote = bytes[i];
            let start = i;
            let (end, next_state) = scan_triple_string(line, i + 3, quote, true);
            out.push(Token {
                kind: TokenKind::StringLit,
                text: &line[start..end],
            });
            *state = next_state;
            i = end;
            continue;
        }

        // JS/TS template literal or Go raw string (`...`) — spans multiple lines
        if mode == GenericMode::Slash && bytes[i] == b'`' {
            flush_plain(&mut out, &mut plain_start, i);
            let start = i;
            let (end, next_state) = scan_multiline_string(line, i + 1, b'`', true);
            out.push(Token {
                kind: TokenKind::StringLit,
                text: &line[start..end],
            });
            *state = next_state;
            i = end;
            continue;
        }

        // Quoted string literal ("...", '...', `...`)
        if bytes[i] == b'"' || bytes[i] == b'\'' || bytes[i] == b'`' {
            flush_plain(&mut out, &mut plain_start, i);
            let quote = bytes[i];
            let start = i;
            let escape = !(mode == GenericMode::Shell && quote == b'\'');
            let end = scan_single_line_string(line, i + 1, quote, escape);
            out.push(Token {
                kind: TokenKind::StringLit,
                text: &line[start..end],
            });
            i = end;
            continue;
        }

        // Identifier (consumed as plain so embedded digits like `foo2` stay plain)
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            if plain_start.is_none() {
                plain_start = Some(i);
            }
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            continue;
        }

        // Numeric literal
        if bytes[i].is_ascii_digit() {
            flush_plain(&mut out, &mut plain_start, i);
            let start = i;
            i = scan_number(bytes, i);
            out.push(Token {
                kind: TokenKind::Number,
                text: &line[start..i],
            });
            continue;
        }

        // Other UTF-8 char -> accumulate into plain run
        if plain_start.is_none() {
            plain_start = Some(i);
        }
        i += next_char_len(line, i);
    }

    flush_plain(&mut out, &mut plain_start, len);
    out
}

/// Tokenize a single line with carried multi-line `state`.
pub fn tokenize_line_with_state<'a>(
    line: &'a str,
    lang: LanguageKind,
    state: &mut LexerState,
) -> Vec<Token<'a>> {
    match lang {
        LanguageKind::Rust => tokenize_rust_line_with_state(line, state),
        LanguageKind::GenericSlash => {
            tokenize_generic_line_with_state(line, GenericMode::Slash, state)
        }
        LanguageKind::GenericHash => {
            tokenize_generic_line_with_state(line, GenericMode::Hash, state)
        }
        LanguageKind::Shell => tokenize_generic_line_with_state(line, GenericMode::Shell, state),
        LanguageKind::Plain => {
            if line.is_empty() {
                Vec::new()
            } else {
                vec![Token {
                    kind: TokenKind::Plain,
                    text: line,
                }]
            }
        }
    }
}

/// Tokenize a single line according to `lang` starting from `LexerState::Normal`.
#[cfg(test)]
pub fn tokenize_line<'a>(line: &'a str, lang: LanguageKind) -> Vec<Token<'a>> {
    let mut state = LexerState::Normal;
    tokenize_line_with_state(line, lang, &mut state)
}

/// Tokenize an entire code block, carrying multi-line lexer state across lines.
#[cfg(test)]
pub fn tokenize_block<'a>(code: &'a str, lang: LanguageKind) -> Vec<Vec<Token<'a>>> {
    let mut state = LexerState::Normal;
    code.lines()
        .map(|line| tokenize_line_with_state(line, lang, &mut state))
        .collect()
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

struct CacheEntry {
    lang: String,
    content_len: usize,
    content_hash: u64,
    lines: Arc<Vec<CachedLine>>,
    last_used: u64,
}

struct TokenCache {
    capacity: usize,
    entries: HashMap<String, CacheEntry>,
    access_clock: u64,
    #[cfg(test)]
    tokenize_count: usize,
}

impl TokenCache {
    fn new(capacity: usize) -> Self {
        Self {
            capacity,
            entries: HashMap::new(),
            access_clock: 0,
            #[cfg(test)]
            tokenize_count: 0,
        }
    }

    fn get_or_tokenize(&mut self, block_key: &str, lang: &str, code: &str) -> Arc<Vec<CachedLine>> {
        let content_len = code.len();
        let content_hash = fnv1a_64(code.as_bytes());

        if let Some(entry) = self.entries.get_mut(block_key)
            && entry.lang == lang
            && entry.content_len == content_len
            && entry.content_hash == content_hash
        {
            self.access_clock = self.access_clock.wrapping_add(1);
            entry.last_used = self.access_clock;
            return Arc::clone(&entry.lines);
        }

        #[cfg(test)]
        {
            self.tokenize_count += 1;
        }

        let lang_kind = classify_language(lang);
        let mut state = LexerState::Normal;
        let tokenized: Vec<CachedLine> = code
            .lines()
            .map(|line| {
                let mut offset = 0;
                let spans: Vec<CachedSpan> = tokenize_line_with_state(line, lang_kind, &mut state)
                    .into_iter()
                    .map(|tok| {
                        let start = offset;
                        let end = start + tok.text.len();
                        offset = end;
                        CachedSpan {
                            kind: tok.kind,
                            range: start..end,
                        }
                    })
                    .collect();
                CachedLine {
                    text: SharedString::from(line.to_string()),
                    spans,
                }
            })
            .collect();

        let arc = Arc::new(tokenized);
        self.access_clock = self.access_clock.wrapping_add(1);
        let now = self.access_clock;

        if let Some(entry) = self.entries.get_mut(block_key) {
            entry.lang.clear();
            entry.lang.push_str(lang);
            entry.content_len = content_len;
            entry.content_hash = content_hash;
            entry.lines = Arc::clone(&arc);
            entry.last_used = now;
            return arc;
        }

        if self.entries.len() >= self.capacity
            && let Some(lru_key) = self
                .entries
                .iter()
                .min_by_key(|(_, e)| e.last_used)
                .map(|(k, _)| k.clone())
        {
            self.entries.remove(&lru_key);
        }

        self.entries.insert(
            block_key.to_string(),
            CacheEntry {
                lang: lang.to_string(),
                content_len,
                content_hash,
                lines: Arc::clone(&arc),
                last_used: now,
            },
        );
        arc
    }
}

const TOKEN_CACHE_CAPACITY: usize = 2048;

thread_local! {
    static TOKEN_CACHE: RefCell<TokenCache> = RefCell::new(TokenCache::new(TOKEN_CACHE_CAPACITY));
}

/// Tokenize a full code block, caching one entry per `block_key` (replacing in-place as
/// content grows while streaming, with LRU eviction when the cache reaches capacity).
/// Cache hits avoid `String` allocations and return an `Arc` clone without re-tokenizing.
pub fn cached_tokenize_block(block_key: &str, lang: &str, code: &str) -> Arc<Vec<CachedLine>> {
    TOKEN_CACHE.with(|cache| cache.borrow_mut().get_or_tokenize(block_key, lang, code))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AppearanceSettings, SurfaceTheme};

    fn srgb_channel_to_linear(c: f32) -> f64 {
        let c = c as f64;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }

    fn relative_luminance(c: Rgba) -> f64 {
        0.2126 * srgb_channel_to_linear(c.r)
            + 0.7152 * srgb_channel_to_linear(c.g)
            + 0.0722 * srgb_channel_to_linear(c.b)
    }

    fn wcag_contrast_ratio(fg: Rgba, bg: Rgba) -> f64 {
        let l1 = relative_luminance(fg);
        let l2 = relative_luminance(bg);
        let (lighter, darker) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
        (lighter + 0.05) / (darker + 0.05)
    }

    #[test]
    fn rust_tokenizer_round_trips_and_classifies_tokens() {
        let sample = [
            "#[derive(Debug)] pub const MAX_ATTEMPTS: u8 = 3; // cap",
            "pub fn retry<'a>(url: &'a str) -> Result<String, usize> {",
            "    let msg = format!(\"attempt {}\", 1_000);",
            "    Ok(msg)",
            "}",
        ];

        for line in sample {
            let tokens = tokenize_rust_line(line);
            let reconstructed: String = tokens.iter().map(|t| t.text).collect();
            assert_eq!(reconstructed, line);
        }

        let tokens = tokenize_rust_line(sample[0]);
        assert!(tokens.iter().any(|t| t.kind == TokenKind::Attribute));
        assert!(tokens.iter().any(|t| t.kind == TokenKind::Keyword && t.text == "pub"));
        assert!(tokens.iter().any(|t| t.kind == TokenKind::Type && t.text == "u8"));
        assert!(tokens.iter().any(|t| t.kind == TokenKind::Number && t.text == "3"));
        assert!(tokens.iter().any(|t| t.kind == TokenKind::Comment));

        let fn_tokens = tokenize_rust_line(sample[1]);
        assert!(fn_tokens.iter().any(|t| t.kind == TokenKind::Lifetime && t.text == "'a"));
        assert!(fn_tokens.iter().any(|t| t.kind == TokenKind::Type && t.text == "Result"));

        let macro_tokens = tokenize_rust_line(sample[2]);
        assert!(macro_tokens.iter().any(|t| t.kind == TokenKind::Macro && t.text == "format!"));
        assert!(macro_tokens.iter().any(|t| t.kind == TokenKind::StringLit));
        assert!(macro_tokens.iter().any(|t| t.kind == TokenKind::Number && t.text == "1_000"));
    }

    #[test]
    fn rust_char_literals_not_equal_and_floats_lex_accurately() {
        let chars_line = r"let xs = ['\n', ' ', '{', 'é', '\u{1F600}', '\x7f'];";
        let tokens = tokenize_rust_line(chars_line);
        let lits: Vec<&str> = tokens
            .iter()
            .filter(|t| t.kind == TokenKind::StringLit)
            .map(|t| t.text)
            .collect();
        assert_eq!(lits, vec![r"'\n'", "' '", "'{'", "'é'", r"'\u{1F600}'", r"'\x7f'"]);
        assert!(!tokens.iter().any(|t| t.kind == TokenKind::Lifetime));

        let neq_line = "if a!=b && foo!(x) {}";
        let neq_tokens = tokenize_rust_line(neq_line);
        assert!(!neq_tokens.iter().any(|t| t.kind == TokenKind::Macro && t.text == "a!"));
        assert!(neq_tokens.iter().any(|t| t.kind == TokenKind::Plain && t.text == "a"));
        assert!(neq_tokens.iter().any(|t| t.kind == TokenKind::Macro && t.text == "foo!"));

        let num_line = "let (a, b, c, r) = (1.5, 1e-3, 2.5E+4_f64, 1..10);";
        let num_tokens = tokenize_rust_line(num_line);
        let nums: Vec<&str> = num_tokens
            .iter()
            .filter(|t| t.kind == TokenKind::Number)
            .map(|t| t.text)
            .collect();
        assert_eq!(nums, vec!["1.5", "1e-3", "2.5E+4_f64", "1", "10"]);
    }

    #[test]
    fn rust_raw_strings_and_multiline_block_comments() {
        let code = concat!(
            "/* block comment\n",
            "   don't start a string here\n",
            "   still comment */ let s = r#\"a\"b\n",
            "   line 2 \"inner\" \"#; let x = 1;"
        );
        let lines = tokenize_block(code, LanguageKind::Rust);
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0].len(), 1);
        assert_eq!(lines[0][0].kind, TokenKind::Comment);
        assert_eq!(lines[1].len(), 1);
        assert_eq!(lines[1][0].kind, TokenKind::Comment);
        assert_eq!(lines[2][0].kind, TokenKind::Comment);
        assert!(lines[2].iter().any(|t| t.kind == TokenKind::StringLit && t.text == "r#\"a\"b"));
        assert_eq!(lines[3][0].kind, TokenKind::StringLit);
        assert_eq!(lines[3][0].text, "   line 2 \"inner\" \"#");
        assert!(lines[3].iter().any(|t| t.kind == TokenKind::Number && t.text == "1"));
    }

    #[test]
    fn js_multiline_block_comments_and_template_literals() {
        let code = concat!(
            "/**\n",
            " * JSDoc with 'apostrophe' and 123\n",
            " */\n",
            "const msg = `hello\n",
            "world ${1 + 2}`;\n",
            "const n = 42;"
        );
        let lines = tokenize_block(code, LanguageKind::GenericSlash);
        assert_eq!(lines[0][0].kind, TokenKind::Comment);
        assert_eq!(lines[1].len(), 1);
        assert_eq!(lines[1][0].kind, TokenKind::Comment);
        assert_eq!(lines[2][0].kind, TokenKind::Comment);
        assert!(lines[3].iter().any(|t| t.kind == TokenKind::StringLit && t.text == "`hello"));
        assert_eq!(lines[4][0].kind, TokenKind::StringLit);
        assert_eq!(lines[4][0].text, "world ${1 + 2}`");
        assert!(lines[5].iter().any(|t| t.kind == TokenKind::Number && t.text == "42"));
    }

    #[test]
    fn python_triple_quoted_strings_span_lines() {
        let code = concat!(
            "doc = \"\"\"first line\n",
            "second line with # not a comment and 99\n",
            "\"\"\"\n",
            "x = 7 # real comment"
        );
        let lines = tokenize_block(code, LanguageKind::GenericHash);
        assert!(lines[0].iter().any(|t| t.kind == TokenKind::StringLit));
        assert_eq!(lines[1].len(), 1);
        assert_eq!(lines[1][0].kind, TokenKind::StringLit);
        assert_eq!(lines[2].len(), 1);
        assert_eq!(lines[2][0].kind, TokenKind::StringLit);
        assert!(lines[3].iter().any(|t| t.kind == TokenKind::Number && t.text == "7"));
        assert!(lines[3].iter().any(|t| t.kind == TokenKind::Comment && t.text == "# real comment"));
    }

    #[test]
    fn bash_hash_only_starts_comment_at_bol_or_after_whitespace() {
        let code = concat!(
            "# leading comment\n",
            "echo $# ${#x} foo#bar # trailing comment\n",
            "echo \"# inside string\""
        );
        let lines = tokenize_block(code, LanguageKind::Shell);
        assert_eq!(lines[0].len(), 1);
        assert_eq!(lines[0][0].kind, TokenKind::Comment);

        let comments_l1: Vec<&str> = lines[1]
            .iter()
            .filter(|t| t.kind == TokenKind::Comment)
            .map(|t| t.text)
            .collect();
        assert_eq!(comments_l1, vec!["# trailing comment"]);

        assert!(!lines[2].iter().any(|t| t.kind == TokenKind::Comment));
        assert!(lines[2].iter().any(|t| t.kind == TokenKind::StringLit && t.text == "\"# inside string\""));
    }

    #[test]
    fn non_ascii_emoji_unterminated_strings_and_full_round_trip() {
        let cases: &[(&str, &str)] = &[
            ("rust", "let greeting = \"héllo 🚀 \\😀\"; // 日本語\nlet c = 'é'; let u = '\\u{1F600}';"),
            ("rust", "let unclosed = \"still open 🚀\nnext line"),
            ("rust", "let raw = r#\"a\"b\nc\"#; let n = 1e-3; if a!=b {}"),
            ("rust", "/* outer /* nested */ still comment\n   end */ let ok = 1.5;"),
            ("tsx", "/** don't break 🚀 */\nconst s = `line1\nline2 😀`; const bad = \"unterminated"),
            ("python", "s = '''multi\nline 🚀'''\nx = \"unterminated\ny = 3 # note"),
            ("bash", "# comment 🚀\necho $# ${#x} foo#bar # end\necho 'unterminated"),
            ("plain", "plain text with 🚀 and café"),
        ];

        for &(lang, code) in cases {
            let kind = classify_language(lang);
            let block_tokens = tokenize_block(code, kind);
            let orig_lines: Vec<&str> = code.lines().collect();
            assert_eq!(block_tokens.len(), orig_lines.len(), "line count mismatch for {lang}");
            for (orig, toks) in orig_lines.iter().zip(block_tokens.iter()) {
                let rebuilt: String = toks.iter().map(|t| t.text).collect();
                assert_eq!(&rebuilt, orig, "round-trip failed for {lang}: {orig:?}");
            }
        }
    }

    #[test]
    fn generic_fallback_colors_strings_numbers_and_comments_and_round_trips() {
        let ts_line = "const v2 = \"hello \\\"world\\\"\" + 42.5; // note";
        let ts_tokens = tokenize_line(ts_line, classify_language("tsx"));
        let reconstructed: String = ts_tokens.iter().map(|t| t.text).collect();
        assert_eq!(reconstructed, ts_line);
        assert!(ts_tokens.iter().any(|t| t.kind == TokenKind::StringLit && t.text == "\"hello \\\"world\\\"\""));
        assert!(ts_tokens.iter().any(|t| t.kind == TokenKind::Number && t.text == "42.5"));
        assert!(ts_tokens.iter().any(|t| t.kind == TokenKind::Comment && t.text == "// note"));
        // Embedded digit in `v2` must remain plain, not a number token
        assert!(!ts_tokens.iter().any(|t| t.kind == TokenKind::Number && t.text == "2"));

        let py_line = "retries = 3 # max retries for 'webhook'";
        let py_tokens = tokenize_line(py_line, classify_language("python"));
        let py_reconstructed: String = py_tokens.iter().map(|t| t.text).collect();
        assert_eq!(py_reconstructed, py_line);
        assert!(py_tokens.iter().any(|t| t.kind == TokenKind::Number && t.text == "3"));
        assert!(py_tokens.iter().any(|t| t.kind == TokenKind::Comment && t.text == "# max retries for 'webhook'"));
    }

    #[test]
    fn classify_language_covers_listed_languages_and_unknown_plain() {
        assert_eq!(classify_language("rust"), LanguageKind::Rust);
        assert_eq!(classify_language("rs"), LanguageKind::Rust);
        assert_eq!(classify_language("rust,no_run"), LanguageKind::Rust);

        for slash_lang in ["js", "ts", "tsx", "go", "json", "c", "cpp", "java"] {
            assert_eq!(
                classify_language(slash_lang),
                LanguageKind::GenericSlash,
                "expected GenericSlash for {slash_lang}"
            );
        }
        for hash_lang in ["python", "toml"] {
            assert_eq!(
                classify_language(hash_lang),
                LanguageKind::GenericHash,
                "expected GenericHash for {hash_lang}"
            );
        }
        for shell_lang in ["bash", "sh", "shell", "zsh"] {
            assert_eq!(
                classify_language(shell_lang),
                LanguageKind::Shell,
                "expected Shell for {shell_lang}"
            );
        }

        assert_eq!(classify_language(""), LanguageKind::Plain);
        assert_eq!(classify_language("text"), LanguageKind::Plain);
        assert_eq!(classify_language("unknownlang"), LanguageKind::Plain);

        let plain = tokenize_line("let x = 42; // raw", classify_language("unknownlang"));
        assert_eq!(plain.len(), 1);
        assert_eq!(plain[0].kind, TokenKind::Plain);
        assert_eq!(plain[0].text, "let x = 42; // raw");
    }

    #[test]
    fn token_cache_replaces_in_place_and_evicts_lru() {
        let mut cache = TokenCache::new(2);
        let first = cache.get_or_tokenize("b1", "rust", "let x = 1;");
        let second = cache.get_or_tokenize("b1", "rust", "let x = 1;");
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(cache.tokenize_count, 1);

        // Streaming growth on b2 replaces in-place without evicting b1
        let _ = cache.get_or_tokenize("b2", "rust", "let a = 1;");
        let _ = cache.get_or_tokenize("b2", "rust", "let a = 1;\nlet b = 2;");
        let _ = cache.get_or_tokenize("b2", "rust", "let a = 1;\nlet b = 2;\nlet c = 3;");
        assert_eq!(cache.entries.len(), 2);

        // Access b1 so b2 becomes least recently used
        let b1_again = cache.get_or_tokenize("b1", "rust", "let x = 1;");
        assert!(Arc::ptr_eq(&first, &b1_again));
        let count_before_b3 = cache.tokenize_count;

        // Inserting b3 must evict b2 (LRU), keeping b1 cached
        let _ = cache.get_or_tokenize("b3", "rust", "let z = 9;");
        assert_eq!(cache.entries.len(), 2);
        let b1_after = cache.get_or_tokenize("b1", "rust", "let x = 1;");
        assert!(Arc::ptr_eq(&first, &b1_after));
        assert_eq!(cache.tokenize_count, count_before_b3 + 1);
    }

    #[test]
    fn syntax_colors_meet_wcag_aa_contrast_on_all_four_surfaces() {
        let themes = [
            SurfaceTheme::AmoledPureBlack,
            SurfaceTheme::ObsidianCharcoal,
            SurfaceTheme::MidnightSlate,
            SurfaceTheme::PaperLight,
        ];
        let kinds = [
            TokenKind::Plain,
            TokenKind::Keyword,
            TokenKind::Type,
            TokenKind::StringLit,
            TokenKind::Number,
            TokenKind::Comment,
            TokenKind::Macro,
            TokenKind::Attribute,
            TokenKind::Lifetime,
            TokenKind::Punct,
        ];
        for theme in themes {
            let p = OledPalette::from_appearance(&AppearanceSettings {
                theme,
                ..AppearanceSettings::default()
            });
            for kind in kinds {
                let c = token_color(kind, &p);
                let ratio = wcag_contrast_ratio(c, p.bg_1);
                assert!(
                    ratio >= 4.5,
                    "token {kind:?} contrast {ratio:.2}:1 < 4.5:1 against bg_1 on {theme:?}"
                );
                assert_ne!(c, p.diff_add_fg, "token {kind:?} must not use diff_add_fg");
                assert_ne!(c, p.diff_del_fg, "token {kind:?} must not use diff_del_fg");
                assert_ne!(c, p.signal, "token {kind:?} must not use signal");
            }
        }
    }
}
