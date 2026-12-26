//! Chat actions: Retry, Regenerate, prompt Copy, clickable file paths in agent text and
//! tool cards, and drag-and-drop attach.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::*;
use gpui_kit::ExternalPaths;

const LINK_SCHEME: &str = "mu-file:";
const RESOLVE_TTL: Duration = Duration::from_secs(60);

// ---------------------------------------------------------------- pure logic

/// A `path`, `path:line` or `path:line:col` reference found in text.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct PathRef {
    pub path: String,
    pub line: Option<u32>,
    pub col: Option<u32>,
}

/// Parses one token as a file reference. Syntax only; whether the file exists is up to the caller.
pub(super) fn parse_path_ref(tok: &str) -> Option<PathRef> {
    let t = tok.trim();
    if t.is_empty() || t.contains("://") || t.starts_with("mailto:") {
        return None;
    }
    if t.chars().any(|c| c.is_control() || "<>\"|?*".contains(c)) {
        return None;
    }
    // `path:12-13, 25` points at line 12.
    let mut rest = match t.find([',', '-', '–']).map_or(0, |_| t.rfind(':').unwrap_or(0)) {
        0 => t,
        colon => {
            let lines = &t[colon + 1..];
            let first = lines.len() - lines.trim_start_matches(|c: char| c.is_ascii_digit()).len();
            let more = lines[first..].chars().all(|c| c.is_ascii_digit() || matches!(c, ',' | '-' | '–' | ' '));
            if first > 0 && more { &t[..colon + 1 + first] } else { t }
        }
    };
    let mut nums: Vec<u32> = Vec::new();
    for _ in 0..2 {
        match rest.rsplit_once(':') {
            Some((head, tail))
                if !head.is_empty()
                    && !tail.is_empty()
                    && tail.len() <= 7
                    && tail.bytes().all(|b| b.is_ascii_digit()) =>
            {
                nums.push(tail.parse().ok()?);
                rest = head;
            }
            _ => break,
        }
    }
    let has_ext = rest
        .rsplit(['/', '\\'])
        .next()
        .and_then(|name| name.rsplit_once('.'))
        .is_some_and(|(stem, ext)| {
            !stem.is_empty()
                && (1..=8).contains(&ext.len())
                && ext.starts_with(|c: char| c.is_ascii_alphabetic())
                && ext.bytes().all(|b| b.is_ascii_alphanumeric())
        });
    // Extensionless paths (`src/bin/tool`) are not linked: too many false positives.
    if !has_ext {
        return None;
    }
    // nums is [last, first]: `path:line:col` pushes col first.
    let (line, col) = match nums.as_slice() {
        [] => (None, None),
        [l] => (Some(*l), None),
        [c, l] => (Some(*l), Some(*c)),
        _ => return None,
    };
    Some(PathRef { path: rest.to_string(), line, col })
}

fn is_lead_junk(c: char) -> bool {
    "([{<\"'*".contains(c)
}
fn is_trail_junk(c: char) -> bool {
    ")]}>\"'*.,;:!".contains(c)
}

fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"/._-~:".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Some(v) = std::str::from_utf8(&b[i + 1..i + 3])
                .ok()
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn link_dest(resolved: &str, r: &PathRef) -> String {
    let mut d = format!("{LINK_SCHEME}{}", percent_encode(resolved));
    if let Some(l) = r.line {
        d.push_str(&format!("?l={l}"));
    }
    d
}

/// Splits a `mu-file:` link destination into (path, line).
pub(super) fn parse_link_dest(dest: &str) -> Option<(String, Option<u32>)> {
    let rest = dest.strip_prefix(LINK_SCHEME)?;
    let (p, q) = rest.split_once("?l=").map_or((rest, None), |(p, l)| (p, l.parse().ok()));
    Some((percent_decode(p), q))
}

/// Rewrites prose markdown so file references that `resolve` accepts become `mu-file:` links.
/// Inline-code spans are matched whole (so paths with spaces work); plain text is matched per
/// whitespace-delimited token. Anything near `[`/`]` is left alone to avoid breaking real links.
pub(super) fn linkify_markdown(
    text: &str,
    resolve: &mut dyn FnMut(&PathRef) -> Option<String>,
) -> String {
    let mut out = String::with_capacity(text.len() + 32);
    let mut it = text.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        if c == '`' {
            // Single-backtick span on one line.
            if let Some(len) = text[i + 1..].find(['`', '\n'])
                && text[i + 1 + len..].starts_with('`')
                && len > 0
            {
                let inner = &text[i + 1..i + 1 + len];
                let end = i + 1 + len + 1;
                if let Some(r) = parse_path_ref(inner)
                    && let Some(res) = resolve(&r)
                {
                    out.push_str(&format!("[`{inner}`]({})", link_dest(&res, &r)));
                } else {
                    out.push_str(&text[i..end]);
                }
                while it.peek().is_some_and(|(j, _)| *j < end) {
                    it.next();
                }
                continue;
            }
            out.push(c);
        } else if c.is_whitespace() {
            out.push(c);
        } else {
            let mut end = i + c.len_utf8();
            while let Some(&(j, d)) = it.peek() {
                if d.is_whitespace() || d == '`' {
                    break;
                }
                end = j + d.len_utf8();
                it.next();
            }
            let run = &text[i..end];
            let lead = run.len() - run.trim_start_matches(is_lead_junk).len();
            let core_full = &run[lead..];
            let core = core_full.trim_end_matches(is_trail_junk);
            let skip = run.contains(['[', ']']);
            let parsed = if skip || core.is_empty() { None } else { parse_path_ref(core) };
            match parsed.and_then(|r| resolve(&r).map(|res| (r, res))) {
                Some((r, res)) => {
                    out.push_str(&run[..lead]);
                    out.push_str(&format!("[{core}]({})", link_dest(&res, &r)));
                    out.push_str(&core_full[core.len()..]);
                }
                None => out.push_str(run),
            }
        }
    }
    out
}

/// Prompt text without the `[Attached: …]` display suffix, or the `📎 name` line of a prompt from the phone.
pub(super) fn strip_attached_suffix(text: &str) -> String {
    let (body, last) = text.rsplit_once('\n').unwrap_or(("", text));
    if last.starts_with("📎 ") {
        return body.trim_end().to_string();
    }
    if text.starts_with("[Attached: ") && text.ends_with(']') && !text.contains('\n') {
        return String::new();
    }
    match text.rfind("\n[Attached: ") {
        Some(i) if text.ends_with(']') => text[..i].trim_end().to_string(),
        _ => text.to_string(),
    }
}

pub(super) fn last_prompt_idx(entries: &[FlightEntry]) -> Option<usize> {
    entries.iter().rposition(|e| matches!(e, FlightEntry::Prompt { .. }))
}

/// True when `idx` is the failed turn's error note and nothing but timing notes follows it.
pub(super) fn is_retry_target(entries: &[FlightEntry], idx: usize) -> bool {
    matches!(entries.get(idx), Some(FlightEntry::SystemNote { is_error: true, text })
        if !text.starts_with(WORKER_ERROR_PREFIX))
        && last_prompt_idx(entries).is_some_and(|p| p < idx)
        && entries[idx + 1..]
            .iter()
            .all(|e| matches!(e, FlightEntry::SystemNote { is_error: false, .. }))
}

// ------------------------------------------------------------ path resolution

thread_local! {
    static RESOLVED: RefCell<HashMap<(String, String), (Instant, Option<String>)>> =
        RefCell::new(HashMap::new());
}

/// Existing file for `r` under `wd` (relative or absolute), as a path relative to `wd` when it
/// lives inside it. Cached briefly so rendering does not stat files every frame.
fn resolve_existing(wd: &Path, r: &PathRef) -> Option<String> {
    let key = (wd.to_string_lossy().into_owned(), r.path.clone());
    let now = Instant::now();
    if let Some(hit) = RESOLVED.with(|c| {
        c.borrow()
            .get(&key)
            .filter(|(t, _)| now.duration_since(*t) < RESOLVE_TTL)
            .map(|(_, v)| v.clone())
    }) {
        return hit;
    }
    let p = Path::new(&r.path);
    // Text from the web may name `\\host\share`: just looking would sign in to that computer.
    if r.path.starts_with(['/', '\\']) && r.path[1..].starts_with(['/', '\\']) && !p.starts_with(wd) {
        return None;
    }
    let full = if p.is_absolute() { p.to_path_buf() } else { wd.join(p) };
    let found = full.is_file().then(|| {
        full.strip_prefix(wd)
            .map(|rel| rel.to_string_lossy().into_owned())
            .unwrap_or_else(|_| full.to_string_lossy().into_owned())
    });
    RESOLVED.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() > 4000 {
            c.clear();
        }
        c.insert(key, (now, found.clone()));
    });
    found
}

/// Agent prose with resolvable file references turned into links.
pub(super) fn linkify_for_dir(text: &str, wd: &str) -> String {
    if !text.contains('.') {
        return text.to_string();
    }
    let wd = PathBuf::from(wd);
    linkify_markdown(text, &mut |r| resolve_existing(&wd, r))
}

/// The existing file of `wd` that `r` names, with forward slashes. Never one outside it.
pub(super) fn project_file(wd: &Path, r: &PathRef) -> Option<String> {
    let p = Path::new(&r.path);
    let outside = p.has_root() && !p.starts_with(wd) || p.components().any(|c| c == std::path::Component::ParentDir);
    (!outside).then(|| resolve_existing(wd, r))?.map(|f| f.replace('\\', "/"))
}

/// Existing files of `wd` that `text` names, each once with the first line it names.
pub(super) fn files_named(text: &str, wd: &str) -> Vec<(String, Option<u32>)> {
    let wd = PathBuf::from(wd);
    let mut out: Vec<(String, Option<u32>)> = Vec::new();
    linkify_markdown(text, &mut |r| {
        let found = project_file(&wd, r)?;
        match out.iter_mut().find(|(f, _)| *f == found) {
            Some((_, line)) => *line = line.or(r.line),
            None => out.push((found, r.line)),
        }
        None
    });
    out
}

// ------------------------------------------------------------------ UI actions

impl MuApp {
    fn chat_action_button(
        id: String,
        label: &'static str,
        p: &OledPalette,
    ) -> gpui_kit::Stateful<Div> {
        div()
            .id(ElementId::Name(SharedString::from(id)))
            .px(px(6.5))
            .py(px(2.))
            .rounded(crate::ui::palette::corner(5.))
            .cursor_pointer()
            .hover(|s| s.bg(p.hover))
            .active(|s| crate::ui::theme::press(s, 0.76))
            .child(div().text_size(crate::ui::theme::ts(11.)).text_color(p.ink_3).child(label))
    }

    /// "Copy" for the user's own prompt bubble (without the `[Attached: …]` suffix).
    pub(super) fn render_prompt_copy_button(
        &self,
        idx: usize,
        p: &OledPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        Self::chat_action_button(format!("copy-prompt-{idx}"), "Copy", p)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    if let Some(FlightEntry::Prompt { text, .. }) =
                        this.active_session().entries.get(idx)
                    {
                        let t = strip_attached_suffix(text);
                        cx.write_to_clipboard(ClipboardItem::new_string(t));
                        this.status_notice = Some("Copied prompt".into());
                    }
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    /// "Regenerate" for the last finished lead turn: rewinds to before its prompt and resends it.
    pub(super) fn render_regenerate_button(
        &self,
        idx: usize,
        p: &OledPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        Self::chat_action_button(format!("regen-turn-{idx}"), "Regenerate", p)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.regenerate_last(window, cx)),
            )
            .into_any_element()
    }

    /// "Retry" on a failed turn's error note: resends the last prompt without rewinding.
    pub(super) fn render_retry_button(&self, idx: usize, p: &OledPalette, cx: &mut Context<Self>) -> AnyElement {
        Self::chat_action_button(format!("retry-note-{idx}"), "Retry", p)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.retry_last(window, cx)),
            )
            .into_any_element()
    }

    fn last_prompt_text(&self) -> Option<String> {
        let entries = &self.active_session().entries;
        match entries.get(last_prompt_idx(entries)?) {
            Some(FlightEntry::Prompt { text, .. }) => Some(strip_attached_suffix(text)),
            _ => None,
        }
    }

    /// Sends `text` as a normal prompt through `submit_prompt`, keeping whatever the user has
    /// typed or staged in the composer intact.
    fn resend_prompt(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let saved_text = self.composer_input.read(cx).value().to_string();
        let saved_images = std::mem::take(&mut self.staged_images);
        let saved_files = std::mem::take(&mut self.staged_files);
        let saved_quote = self.reply_quote.take();
        self.set_composer_text(text, window, cx);
        self.submit_prompt(window, cx);
        self.staged_images = saved_images;
        self.staged_files = saved_files;
        self.reply_quote = saved_quote;
        self.set_composer_text(saved_text, window, cx);
        // The send above saved an empty composer.
        self.save_window_state(cx);
    }

    fn retry_last(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_running() || self.has_modal_overlay_open() || self.active_edit_target().is_some() {
            return;
        }
        match self.last_prompt_text().filter(|t| !t.trim().is_empty()) {
            Some(t) => self.resend_prompt(t, window, cx),
            None => {
                self.status_notice = Some("Nothing to retry".into());
                cx.notify();
            }
        }
    }

    fn regenerate_last(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_running() || self.has_modal_overlay_open() || self.active_edit_target().is_some() {
            return;
        }
        let sid = self.active_session().id.clone();
        if self.fs_ops_in_flight.contains(&sid) || self.dir_has_fs_op(&self.active_session().working_dir) {
            self.status_notice = Some("File operation in progress…".into());
            cx.notify();
            return;
        }
        let Some(text) = self.last_prompt_text().filter(|t| !t.trim().is_empty()) else {
            self.status_notice = Some("Nothing to regenerate".into());
            cx.notify();
            return;
        };
        let sess = self.active_session_mut();
        let Some(prompt_id) = last_prompt_idx(&sess.entries).and_then(|i| match &sess.entries[i] {
            FlightEntry::Prompt { id, .. } => Some(id.clone()),
            _ => None,
        }) else {
            return;
        };
        if let Some(pos) = rewind_before_prompt(&mut sess.entries, &prompt_id) {
            sess.memory.clamp_watermarks(pos);
            self.forget_from(&sid, pos);
        }
        self.resend_prompt(text, window, cx);
    }

    /// Opens a clicked `mu-file:` link (or a plain URL) from agent markdown.
    pub(super) fn open_chat_link(&mut self, dest: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((rel, line)) = parse_link_dest(dest) else {
            cx.open_url(dest);
            return;
        };
        self.open_file_at(rel, line, window, cx);
    }

    pub(super) fn open_file_at(
        &mut self,
        rel: String,
        line: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.files_open {
            self.toggle_files(window, cx);
        }
        // The preview shows part of a long file: the part with the target.
        let first = line.map_or(0, |l| (l as usize).saturating_sub(60));
        self.open_file_preview_from(rel, first, cx);
        self.preview_file_line = line;
        // Land a few lines above the target so it reads in context.
        let top = line.map_or(0, |l| (l as usize).saturating_sub(6 + first));
        self.preview_scroll.scroll_to_top_of_item(top);
        self.preview_scroll_target.set(Some((top, std::time::Instant::now())));
        cx.notify();
    }

    /// Link handler for agent markdown, bound to this view.
    pub(super) fn chat_link_handler(
        cx: &mut Context<Self>,
    ) -> impl Fn(&SharedString, &ClickEvent, &mut Window, &mut App) + Send + Sync + 'static {
        let weak = cx.entity().downgrade();
        move |dest, _, window, cx| {
            let dest = dest.to_string();
            let _ = weak.update(cx, |this, cx| this.open_chat_link(&dest, window, cx));
        }
    }

    /// A tool card's target text; a clickable link when it names an existing file.
    pub(super) fn render_tool_target(&self, target: &str, p: &OledPalette, cx: &mut Context<Self>) -> AnyElement {
        let plain = || div().text_size(crate::ui::theme::ts(11.5)).text_color(p.ink_1).child(target.to_string());
        let sess = self.active_session();
        if !sess.has_folder() {
            return plain().into_any_element();
        }
        let Some(r) = parse_path_ref(target) else {
            return plain().into_any_element();
        };
        let Some(rel) = resolve_existing(Path::new(&sess.working_dir), &r) else {
            return plain().into_any_element();
        };
        let line = r.line;
        div()
            .id(ElementId::Name(SharedString::from(format!("tool-link-{target}"))))
            .text_size(crate::ui::theme::ts(11.5))
            .text_color(p.signal_soft_fg)
            .cursor_pointer()
            .hover(|s| s.opacity(0.8))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.open_file_at(rel.clone(), line, window, cx);
                }),
            )
            .child(target.to_string())
            .into_any_element()
    }

    /// Attaches dropped files/images exactly like the attach button does.
    pub(super) fn attach_dropped(&mut self, paths: &ExternalPaths, cx: &mut Context<Self>) {
        if self.has_modal_overlay_open() {
            return;
        }
        let files: Vec<PathBuf> = paths.paths().iter().filter(|p| p.is_file()).cloned().collect();
        if files.is_empty() {
            return;
        }
        self.attach_paths_future(std::future::ready(files), cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
use gpui_kit::ExternalPaths;

    fn pr(p: &str, l: Option<u32>, c: Option<u32>) -> Option<PathRef> {
        Some(PathRef { path: p.into(), line: l, col: c })
    }

    #[test]
    fn parses_paths_with_lines() {
        assert_eq!(parse_path_ref("src/main.rs"), pr("src/main.rs", None, None));
        assert_eq!(parse_path_ref("src/main.rs:5:3"), pr("src/main.rs", Some(5), Some(3)));
        assert_eq!(parse_path_ref("src/main.rs:5"), pr("src/main.rs", Some(5), None));
        assert_eq!(
            parse_path_ref(r"C:\My Code\x.rs:12"),
            pr(r"C:\My Code\x.rs", Some(12), None)
        );
        assert_eq!(parse_path_ref("Cargo.toml"), pr("Cargo.toml", None, None));
        for lines in ["12-13", "12–13, 25", "12,45"] {
            assert_eq!(parse_path_ref(&format!("src/my-app.rs:{lines}")), pr("src/my-app.rs", Some(12), None));
        }
        assert_eq!(parse_path_ref("src/my-app.rs:5:3"), pr("src/my-app.rs", Some(5), Some(3)));
        assert_eq!(files_named("src\\main.rs src/main.rs", env!("CARGO_MANIFEST_DIR")), [("src/main.rs".into(), None)]);
        let outside = r"C:\Windows\win.ini ../mu/Cargo.toml src/../Cargo.toml \\localhost\c$\Windows\win.ini";
        assert_eq!(files_named(outside, env!("CARGO_MANIFEST_DIR")), []);
        assert_eq!(linkify_for_dir(r"\\localhost\c$\Windows\win.ini", env!("CARGO_MANIFEST_DIR")), r"\\localhost\c$\Windows\win.ini");
        assert_eq!(files_named("`Cargo.toml` and `Cargo.toml:2-3`, not gone-x.rs", env!("CARGO_MANIFEST_DIR")), [("Cargo.toml".into(), Some(2))]);
    }

    #[test]
    fn rejects_non_paths() {
        for t in ["1:2", "12:30:45", "https://example.com/a.rs", "e.g.", "v1.2", "hello", "", "a<b>.rs"] {
            assert_eq!(parse_path_ref(t), None, "{t}");
        }
    }

    #[test]
    fn linkifies_plain_and_code_spans() {
        let mut seen = Vec::new();
        let out = linkify_markdown(
            "See src/main.rs:5, and `C:\\My Code\\x.rs:12` but not nope.rs or [a](b.rs) 1:2.",
            &mut |r| {
                seen.push(r.path.clone());
                (r.path != "nope.rs").then(|| r.path.clone())
            },
        );
        assert!(out.contains("[src/main.rs:5](mu-file:src/main.rs?l=5),"), "{out}");
        assert!(out.contains("[`C:\\My Code\\x.rs:12`](mu-file:C:%5CMy%20Code%5Cx.rs?l=12)"), "{out}");
        assert!(out.contains("not nope.rs or [a](b.rs) 1:2."), "{out}");
        assert!(!seen.iter().any(|s| s == "b.rs"));
    }

    #[test]
    fn link_dest_roundtrips() {
        let r = PathRef { path: "x".into(), line: Some(7), col: None };
        let d = link_dest(r"C:\My Code\x.rs", &r);
        assert_eq!(parse_link_dest(&d), Some((r"C:\My Code\x.rs".to_string(), Some(7))));
        assert_eq!(parse_link_dest("https://a.b"), None);
    }

    #[test]
    fn strips_attach_suffix() {
        assert_eq!(strip_attached_suffix("fix it\n[Attached: a.png, b.txt]"), "fix it");
        assert_eq!(strip_attached_suffix("[Attached: a.png]"), "");
        assert_eq!(strip_attached_suffix("plain"), "plain");
        assert_eq!(strip_attached_suffix("fix it\n📎 a.png  📎 b.txt"), "fix it");
        assert_eq!(strip_attached_suffix("📎 a.png"), "");
    }

    #[test]
    fn retry_only_on_trailing_error() {
        let prompt = FlightEntry::Prompt {
            id: "p".into(),
            text: "x".into(),
            timestamp: Local::now(),
            checkpoint: None,
            badge: None,
        };
        let note = |e: bool| FlightEntry::SystemNote { text: "boom".into(), is_error: e };
        let v = vec![prompt, note(true), note(false)];
        assert!(is_retry_target(&v, 1));
        assert!(!is_retry_target(&v, 2));
        assert!(!is_retry_target(&v[..1], 0));
    }
}
