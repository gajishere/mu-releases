//! Pictures and videos shown inside a conversation: which paths may be opened, what they are,
//! how they sit in the transcript, and decoding pictures. Paths come from model output, so they are
//! untrusted: only supported media (extension and content) is read, and never from the network.

use std::borrow::Cow;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

use image::{AnimationDecoder, DynamicImage, Frame, ImageDecoder, RgbaImage};

pub const MAX_FILES: usize = 12;
const MAX_PICTURE_BYTES: u64 = 60 * 1024 * 1024;
const MAX_SVG_BYTES: u64 = 5 * 1024 * 1024;
/// Decoded frames of one animation; past this only its first frame is kept.
const MAX_ANIMATION_BYTES: usize = 48 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Picture,
    Video,
}

pub fn kind_of(path: &Path) -> Option<Kind> {
    match extension(path).as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "svg" => Some(Kind::Picture),
        "mp4" | "m4v" | "mov" | "webm" | "mkv" => Some(Kind::Video),
        _ => None,
    }
}

fn extension(path: &Path) -> String {
    path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase()
}

#[derive(Debug, PartialEq, Eq)]
pub enum Source {
    File(PathBuf),
    /// An `http(s)` address: shown as a card, never fetched.
    Web(String),
    /// A network share, another scheme, or a relative path with no folder to start from.
    Refused,
}

/// `\\server\share`, `//server/share` and `\\?\…` forms. Opening one can hand Windows credentials to
/// the other machine, so they are refused before any file system call.
pub fn is_network(path: &str) -> bool {
    let mut c = path.chars();
    matches!((c.next(), c.next()), (Some('\\' | '/'), Some('\\' | '/')))
}

pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%' && i + 2 < b.len() && let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
            out.push((h * 16 + l) as u8);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn resolve(src: &str, working_dir: Option<&str>) -> Source {
    let src = src.trim();
    let lower = src.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return Source::Web(src.to_string());
    }
    let path = if lower.starts_with("file:") {
        let mut rest = &src[5..];
        if let Some(after) = rest.strip_prefix("//") {
            // `file:///C:/x` has an empty host; anything but localhost is a share.
            let (host, path) = after.split_once('/').map_or((after, ""), |(h, p)| (h, p));
            // Four slashes is the other way of writing a share.
            if !(host.is_empty() || host.eq_ignore_ascii_case("localhost")) || path.starts_with('/') {
                return Source::Refused;
            }
            rest = path;
        }
        let decoded = percent_decode(rest);
        // `/C:/x` keeps its drive; a Unix-style `/home/x` keeps its slash.
        let trimmed = decoded.trim_start_matches('/');
        if trimmed.as_bytes().get(1) == Some(&b':') { trimmed.to_string() } else if cfg!(windows) { decoded } else { format!("/{trimmed}") }
    } else {
        src.to_string()
    };
    if path.is_empty() || is_network(&path) {
        return Source::Refused;
    }
    // A colon anywhere but after a drive letter is another scheme or an alternate data stream.
    let drive = path.len() > 2 && path.as_bytes()[1] == b':' && path.as_bytes()[0].is_ascii_alphabetic();
    if path[if drive { 2 } else { 0 }..].contains(':') || (drive && !matches!(path.as_bytes()[2], b'/' | b'\\')) {
        return Source::Refused;
    }
    let path = PathBuf::from(if cfg!(windows) { path.replace('/', "\\") } else { path });
    if path.is_absolute() {
        return Source::File(path);
    }
    match working_dir.filter(|wd| !wd.is_empty() && !is_network(wd)) {
        Some(wd) => {
            let joined = Path::new(wd).join(path);
            // The shell and the media engine want one kind of slash throughout.
            Source::File(if cfg!(windows) { PathBuf::from(joined.to_string_lossy().replace('/', "\\")) } else { joined })
        }
        None => Source::Refused,
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum CheckError {
    Missing,
    Unsupported,
    TooBig,
}

impl CheckError {
    pub fn message(&self) -> &'static str {
        match self {
            CheckError::Missing => "file not found",
            CheckError::Unsupported => "not a supported picture or video",
            CheckError::TooBig => "picture is too large",
        }
    }
}

/// The file exists, its extension is supported, its first bytes agree, and a picture is not huge.
pub fn check(path: &Path) -> Result<Kind, CheckError> {
    if is_network(&path.to_string_lossy()) {
        return Err(CheckError::Unsupported);
    }
    let kind = kind_of(path).ok_or(CheckError::Unsupported)?;
    let meta = std::fs::metadata(path).map_err(|_| CheckError::Missing)?;
    if !meta.is_file() {
        return Err(CheckError::Missing);
    }
    let ext = extension(path);
    let cap = if ext == "svg" { MAX_SVG_BYTES } else { MAX_PICTURE_BYTES };
    if kind == Kind::Picture && meta.len() > cap {
        return Err(CheckError::TooBig);
    }
    let mut head = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(4096).read_to_end(&mut head))
        .map_err(|_| CheckError::Missing)?;
    if sniff(&head, &ext) { Ok(kind) } else { Err(CheckError::Unsupported) }
}

fn sniff(head: &[u8], ext: &str) -> bool {
    match ext {
        "svg" => {
            let text = String::from_utf8_lossy(head);
            text.trim_start_matches('\u{feff}').trim_start().starts_with('<') && text.contains("<svg")
        }
        "mp4" | "m4v" | "mov" => {
            matches!(head.get(4..8), Some(b"ftyp" | b"moov" | b"mdat" | b"wide" | b"free" | b"skip"))
        }
        "webm" | "mkv" => head.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]),
        // A picture with the wrong picture extension still decodes by its content.
        _ => image::guess_format(head).is_ok(),
    }
}

/// The files of a `show_media` call, resolved and checked. The error names the first bad one.
// ponytail: reads a few header bytes of at most 12 files on the UI thread, where the control
// action answers; make the action reply later if a slow disk ever shows.
pub fn checked_files(params: &serde_json::Value, working_dir: Option<&str>) -> Result<Vec<String>, String> {
    let list = params["files"].as_array().filter(|l| !l.is_empty()).ok_or("Expected `{\"files\":[\"out/a.png\"],\"caption\":\"...\"}`")?;
    if list.len() > MAX_FILES {
        return Err(format!("At most {MAX_FILES} files at a time"));
    }
    list.iter()
        .map(|v| {
            let name = v.as_str().ok_or("`files` must be a list of paths")?;
            let Source::File(path) = resolve(name, working_dir) else {
                return Err(format!("{name}: only local files can be shown"));
            };
            check(&path).map_err(|e| format!("{name}: {}", e.message()))?;
            Ok(path.to_string_lossy().into_owned())
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Pictures in Markdown
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    pub alt: String,
    pub src: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Piece {
    Text(String),
    Media(Vec<Shown>),
}

/// Cuts `![alt](src)` pictures out of a prose segment. A line holding only pictures becomes a
/// picture block where it stands (consecutive ones share a grid). A picture inside a sentence, list
/// item or table leaves its caption there and is shown after that paragraph. `None`: no pictures.
pub fn split_prose(text: &str) -> Option<Vec<Piece>> {
    if !text.contains("![") {
        return None;
    }
    let mut pieces: Vec<Piece> = Vec::new();
    let mut prose = String::new();
    let mut after: Vec<Shown> = Vec::new();
    let mut found = false;
    for line in text.lines() {
        let (rest, pictures) = take_pictures(line);
        found |= !pictures.is_empty();
        if pictures.is_empty() {
            if line.trim().is_empty() && !after.is_empty() {
                push_text(&mut pieces, &mut prose);
                pieces.push(Piece::Media(std::mem::take(&mut after)));
            }
            prose.push_str(line);
            prose.push('\n');
        } else if only_markers(&rest.bare) {
            push_text(&mut pieces, &mut prose);
            match pieces.last_mut() {
                Some(Piece::Media(group)) => group.extend(pictures),
                _ => pieces.push(Piece::Media(pictures)),
            }
        } else {
            prose.push_str(&rest.labelled);
            prose.push('\n');
            after.extend(pictures);
        }
    }
    push_text(&mut pieces, &mut prose);
    if !after.is_empty() {
        pieces.push(Piece::Media(after));
    }
    found.then_some(pieces)
}

fn push_text(pieces: &mut Vec<Piece>, prose: &mut String) {
    let text = std::mem::take(prose);
    if !text.trim().is_empty() {
        pieces.push(Piece::Text(text.trim_matches('\n').to_string()));
    }
}

/// Nothing left but list bullets, numbering and quote marks.
fn only_markers(s: &str) -> bool {
    s.split_whitespace().all(|w| {
        matches!(w, "-" | "*" | "+" | ">") || w.strip_suffix(['.', ')']).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    })
}

struct Rest {
    /// The line without its pictures.
    bare: String,
    /// The line with each picture replaced by its caption.
    labelled: String,
}

fn take_pictures(line: &str) -> (Rest, Vec<Shown>) {
    let (mut bare, mut labelled, mut out) = (String::new(), String::new(), Vec::new());
    let mut in_code = false;
    let mut i = 0;
    while i < line.len() {
        let tail = &line[i..];
        if !in_code && tail.starts_with("![") && let Some((shown, len)) = parse_picture(tail) {
            labelled.push_str(&if shown.alt.is_empty() { file_name(&shown.src) } else { shown.alt.clone() });
            out.push(shown);
            i += len;
            continue;
        }
        let c = tail.chars().next().unwrap_or(' ');
        in_code ^= c == '`';
        bare.push(c);
        labelled.push(c);
        i += c.len_utf8();
    }
    (Rest { bare, labelled }, out)
}

/// `![alt](dest "title")` at the start of `s`, and its length. Windows paths with spaces and
/// backslashes are taken as written. `data:` pictures stay with the Markdown view.
fn parse_picture(s: &str) -> Option<(Shown, usize)> {
    let close = |from: usize, open: u8, shut: u8| {
        let mut depth = 1;
        s.bytes().enumerate().skip(from).find_map(|(i, b)| {
            depth += i32::from(b == open) - i32::from(b == shut);
            (depth == 0).then_some(i)
        })
    };
    let alt_end = close(2, b'[', b']')?;
    if s.as_bytes().get(alt_end + 1) != Some(&b'(') {
        return None;
    }
    let end = close(alt_end + 2, b'(', b')')?;
    let mut dest = s[alt_end + 2..end].trim();
    if let Some(angled) = dest.strip_prefix('<') {
        dest = angled.split_once('>')?.0;
    } else {
        for quote in ['"', '\''] {
            if let Some(body) = dest.strip_suffix(quote)
                && let Some(at) = body.rfind(&format!(" {quote}"))
            {
                dest = body[..at].trim_end();
            }
        }
    }
    if dest.is_empty() || dest.starts_with("data:") {
        return None;
    }
    let src = if dest.to_ascii_lowercase().starts_with("http") || dest.to_ascii_lowercase().starts_with("file:") {
        dest.to_string()
    } else {
        percent_decode(dest)
    };
    Some((Shown { alt: s[2..alt_end].trim().to_string(), src }, end + 1))
}

pub fn file_name(path: &str) -> String {
    let path = path.trim_end_matches(['/', '\\']);
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_string()
}

// ---------------------------------------------------------------------------
// The `show_media` transcript note
// ---------------------------------------------------------------------------

/// Sits between the plain text of a media note (what the phone, search and exports show) and its
/// data. A system note rather than a new entry kind, so an older mu can still read the sessions.
const NOTE_SEP: char = '\u{1f}';

pub fn note_text(files: &[String], caption: Option<&str>) -> String {
    let names: Vec<String> = files.iter().map(|f| file_name(f)).collect();
    let caption_line = caption.map(|c| format!(": {c}")).unwrap_or_default();
    let data = serde_json::json!({"files": files, "caption": caption});
    format!("Showed {}{caption_line}{NOTE_SEP}{data}", names.join(", "))
}

pub fn parse_note(text: &str) -> Option<(Vec<String>, Option<String>)> {
    let (_, data) = text.split_once(NOTE_SEP)?;
    let data: serde_json::Value = serde_json::from_str(data).ok()?;
    let files = data["files"].as_array()?.iter().filter_map(|f| f.as_str().map(String::from)).take(MAX_FILES).collect();
    Some((files, data["caption"].as_str().map(String::from)))
}

pub fn plain_note(text: &str) -> &str {
    text.split_once(NOTE_SEP).map_or(text, |(plain, _)| plain)
}

// ---------------------------------------------------------------------------
// Attachments on a sent prompt
// ---------------------------------------------------------------------------

/// How an attachment is written on the prompt's `[Attached: …]` line: media keeps its path (in
/// `<>`, which no Windows path contains) so the sent message can show it.
pub fn attach_label(name: &str, path: Option<&Path>) -> String {
    match path {
        Some(p) if kind_of(p).is_some() => format!("<{}>", p.display()),
        _ => name.to_string(),
    }
}

/// The prompt without its attachment line, and `(name, path)` for each media file on it.
pub fn prompt_media(text: &str) -> (&str, Vec<(String, String)>, Vec<String>) {
    let (body, last) = text.rsplit_once('\n').unwrap_or(("", text));
    let items: Vec<&str> = if let Some(list) = last.strip_prefix("[Attached: ").and_then(|l| l.strip_suffix(']')) {
        vec![list]
    } else if last.starts_with("📎 ") {
        last.split("📎 ").collect()
    } else {
        return (text, Vec::new(), Vec::new());
    };
    let (mut media, mut others) = (Vec::new(), Vec::new());
    for item in items {
        let mut rest = item.trim().trim_end_matches(',').trim();
        while !rest.is_empty() {
            if let Some((path, tail)) = rest.strip_prefix('<').and_then(|r| r.split_once('>')) {
                media.push((file_name(path), path.to_string()));
                rest = tail.trim_start_matches(',').trim();
            } else {
                let (name, tail) = rest.split_once(", ").unwrap_or((rest, ""));
                others.push(name.to_string());
                rest = tail.trim();
            }
        }
    }
    (body, media, others)
}

/// Attachment paths shortened to their names, for the phone.
pub fn plain_prompt(text: &str) -> Cow<'_, str> {
    let (body, media, others) = prompt_media(text);
    if media.is_empty() {
        return Cow::Borrowed(text);
    }
    let names: Vec<String> = media.into_iter().map(|m| m.0).chain(others).collect();
    let line = format!("[Attached: {}]", names.join(", "));
    Cow::Owned(if body.is_empty() { line } else { format!("{body}\n{line}") })
}

// ---------------------------------------------------------------------------
// Decoding (call off the UI thread)
// ---------------------------------------------------------------------------

/// A decoded picture, BGRA as GPUI draws it.
pub struct Decoded {
    pub frames: Vec<Frame>,
    /// Size of the file's picture, which can be larger than the frames.
    pub natural: (u32, u32),
}

/// Size from the header alone, so the transcript can reserve the room before the decode ends.
pub fn probe(path: &Path) -> Option<(u32, u32)> {
    if check(path) != Ok(Kind::Picture) || extension(path) == "svg" {
        return None;
    }
    let mut decoder = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?.into_decoder().ok()?;
    let (w, h) = decoder.dimensions();
    let turned = matches!(
        decoder.orientation(),
        Ok(image::metadata::Orientation::Rotate90
            | image::metadata::Orientation::Rotate270
            | image::metadata::Orientation::Rotate90FlipH
            | image::metadata::Orientation::Rotate270FlipH)
    );
    Some(if turned { (h, w) } else { (w, h) })
}

/// Decodes a picture no larger than `max_w` x `max_h` pixels.
pub fn decode(path: &Path, max_w: u32, max_h: u32) -> Result<Decoded, CheckError> {
    check(path)?;
    let bytes = std::fs::read(path).map_err(|_| CheckError::Missing)?;
    if extension(path) == "svg" {
        return decode_svg(&bytes, max_w, max_h);
    }
    let broken = |_| CheckError::Unsupported;
    let format = image::guess_format(&bytes).map_err(broken)?;
    let fit = |img: DynamicImage| {
        if img.width() > max_w || img.height() > max_h { img.thumbnail(max_w, max_h) } else { img }
    };
    let bgra = |img: DynamicImage| {
        let mut data = img.into_rgba8();
        data.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
        data
    };
    let animation = match format {
        image::ImageFormat::Gif => image::codecs::gif::GifDecoder::new(Cursor::new(&bytes)).ok().map(|d| d.into_frames()),
        image::ImageFormat::WebP => image::codecs::webp::WebPDecoder::new(Cursor::new(&bytes))
            .ok()
            .filter(|d| d.has_animation())
            .map(|d| d.into_frames()),
        _ => None,
    };
    if let Some(animation) = animation {
        let (mut frames, mut natural, mut used) = (Vec::new(), (0, 0), 0);
        for frame in animation {
            let Ok(frame) = frame else { break };
            let delay = frame.delay();
            let img = DynamicImage::ImageRgba8(frame.into_buffer());
            natural = (img.width(), img.height());
            let data = bgra(fit(img));
            used += data.len();
            if used > MAX_ANIMATION_BYTES {
                frames.truncate(1);
                break;
            }
            frames.push(Frame::from_parts(data, 0, 0, delay));
        }
        return if frames.is_empty() { Err(CheckError::Unsupported) } else { Ok(Decoded { frames, natural }) };
    }
    let mut reader = image::ImageReader::with_format(Cursor::new(&bytes), format);
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(768 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(broken)?;
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(decoder).map_err(broken)?;
    img.apply_orientation(orientation);
    let natural = (img.width(), img.height());
    Ok(Decoded { frames: vec![Frame::new(bgra(fit(img)))], natural })
}

fn decode_svg(bytes: &[u8], max_w: u32, max_h: u32) -> Result<Decoded, CheckError> {
    use resvg::{tiny_skia, usvg};
    static FONTS: std::sync::LazyLock<std::sync::Arc<usvg::fontdb::Database>> = std::sync::LazyLock::new(|| {
        let mut db = usvg::fontdb::Database::new();
        db.load_system_fonts();
        std::sync::Arc::new(db)
    });
    let options = usvg::Options {
        fontdb: FONTS.clone(),
        // An SVG may name other files, including ones on a network share: none are opened.
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: usvg::ImageHrefResolver::default_data_resolver(),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    };
    let tree = usvg::Tree::from_data(bytes, &options).map_err(|_| CheckError::Unsupported)?;
    let size = tree.size();
    let scale = (max_w as f32 / size.width()).min(max_h as f32 / size.height()).min(2.0);
    let (w, h) = ((size.width() * scale).round().max(1.0), (size.height() * scale).round().max(1.0));
    let mut pixmap = tiny_skia::Pixmap::new(w as u32, h as u32).ok_or(CheckError::Unsupported)?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    let data: Vec<u8> = pixmap
        .pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.blue(), c.green(), c.red(), c.alpha()]
        })
        .collect();
    let data = RgbaImage::from_raw(w as u32, h as u32, data).ok_or(CheckError::Unsupported)?;
    Ok(Decoded { frames: vec![Frame::new(data)], natural: (size.width().ceil() as u32, size.height().ceil() as u32) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(src: &str) -> Source {
        resolve(src, Some(r"C:\work dir"))
    }

    #[test]
    #[cfg(windows)]
    fn paths_resolve_and_network_ones_are_refused() {
        let at = |p: &str| Source::File(PathBuf::from(p));
        assert_eq!(file(r"C:\My Pictures\a b.png"), at(r"C:\My Pictures\a b.png"));
        assert_eq!(file("C:/x/a.png"), at(r"C:\x\a.png"));
        assert_eq!(file("file:///C:/My%20Pictures/a.png"), at(r"C:\My Pictures\a.png"));
        assert_eq!(file("out/a.png"), at(r"C:\work dir\out\a.png"));
        assert_eq!(resolve("a.mp4", Some("C:/w/p")), at(r"C:\w\p\a.mp4"));
        assert_eq!(file("https://x.test/a.png"), Source::Web("https://x.test/a.png".into()));
        for bad in [r"\\server\share\a.png", "//server/share/a.png", "file://server/a.png", "file:////server/a.png",
            r"\\?\UNC\server\a.png", r"\/server/a.png", "file:///%5C%5Cserver/a.png", "ftp://x/a.png",
            "javascript:alert(1)", "C:a.png", "a.png:stream"]
        {
            assert_eq!(file(bad), Source::Refused, "{bad}");
        }
        assert_eq!(resolve("a.png", None), Source::Refused);
        assert_eq!(resolve("a.png", Some(r"\\server\share")), Source::Refused);
    }

    #[test]
    fn markdown_pictures_are_cut_out() {
        let shown = |alt: &str, src: &str| Shown { alt: alt.into(), src: src.into() };
        assert_eq!(split_prose("no pictures [a](b.png)"), None);
        assert_eq!(split_prose("write `![a](b.png)` for one"), None);
        assert_eq!(
            split_prose("Before:\n\n- ![one](C:\\My Pictures\\a (1).png)\n![](<b b.png> \"t\")\n\nAfter").unwrap(),
            vec![
                Piece::Text("Before:".into()),
                Piece::Media(vec![shown("one", r"C:\My Pictures\a (1).png"), shown("", "b b.png")]),
                Piece::Text("After".into()),
            ]
        );
        assert_eq!(
            split_prose("| x | ![chart](c%20d.png) |\n|--|--|").unwrap(),
            vec![Piece::Text("| x | chart |\n|--|--|".into()), Piece::Media(vec![shown("chart", "c d.png")])]
        );
    }

    #[test]
    fn notes_and_attachment_lines_round_trip() {
        let files = vec![r"C:\a b\film.mp4".to_string()];
        let note = note_text(&files, Some("cut 2"));
        assert_eq!(plain_note(&note), "Showed film.mp4: cut 2");
        assert_eq!(parse_note(&note), Some((files, Some("cut 2".into()))));
        assert_eq!(parse_note("Run stopped by user."), None);

        let label = attach_label("a, b.png", Some(Path::new(r"C:\x, y\a, b.png")));
        let text = format!("look\n[Attached: {label}, notes.txt]");
        let (body, media, others) = prompt_media(&text);
        assert_eq!(body, "look");
        assert_eq!(media, vec![("a, b.png".to_string(), r"C:\x, y\a, b.png".to_string())]);
        assert_eq!(others, vec!["notes.txt"]);
        assert_eq!(plain_prompt(&text), "look\n[Attached: a, b.png, notes.txt]");
        assert_eq!(prompt_media(r"📎 <C:\p.jpg>  📎 d.pdf").1.len(), 1);
        assert_eq!(plain_prompt("[Attached: old.png]"), "[Attached: old.png]");
    }

    #[test]
    fn a_saved_media_note_survives_and_old_entries_still_load() {
        use crate::model::FlightEntry;
        let note = note_text(&[r"C:\a b\x.png".to_string()], None);
        let saved = serde_json::to_string(&FlightEntry::SystemNote { text: note.clone(), is_error: false }).unwrap();
        let FlightEntry::SystemNote { text, .. } = serde_json::from_str(&saved).unwrap() else { panic!() };
        assert_eq!(text, note);
        assert!(parse_note(&text).is_some());
        let old: FlightEntry = serde_json::from_str(r#"{"SystemNote":{"text":"Run stopped.","is_error":true}}"#).unwrap();
        assert!(matches!(old, FlightEntry::SystemNote { text, .. } if parse_note(&text).is_none()));
    }

    #[test]
    fn only_supported_content_is_read_and_big_pictures_are_shrunk() {
        let dir = std::env::temp_dir().join(format!("mu-media-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("big.png");
        image::RgbImage::new(2000, 1000).save(&png).unwrap();
        assert_eq!(check(&png), Ok(Kind::Picture));
        assert_eq!(probe(&png), Some((2000, 1000)));
        let d = decode(&png, 640, 420).unwrap();
        assert_eq!((d.natural, d.frames[0].buffer().dimensions()), ((2000, 1000), (640, 320)));

        let fake = dir.join("fake.mp4");
        std::fs::write(&fake, "not a video").unwrap();
        assert_eq!(check(&fake), Err(CheckError::Unsupported));
        std::fs::write(dir.join("a.exe"), "MZ").unwrap();
        assert_eq!(check(&dir.join("a.exe")), Err(CheckError::Unsupported));
        assert_eq!(check(&dir.join("gone.png")), Err(CheckError::Missing));
        let show = |v: serde_json::Value| checked_files(&v, dir.to_str());
        assert_eq!(show(serde_json::json!({"files": ["big.png"]})).unwrap(), vec![png.to_string_lossy()]);
        assert!(show(serde_json::json!({"files": ["gone.png"]})).unwrap_err().contains("file not found"));
        assert!(show(serde_json::json!({"files": [r"\\server\a.png"]})).unwrap_err().contains("only local"));
        assert!(show(serde_json::json!({"files": vec!["big.png"; 13]})).unwrap_err().contains("At most 12"));
        assert!(show(serde_json::json!({})).is_err());

        let svg = dir.join("a.svg");
        std::fs::write(&svg, r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><image href="\\server\x.png" width="9" height="9"/><rect width="40" height="20" fill="red"/></svg>"#).unwrap();
        let d = decode(&svg, 640, 420).unwrap();
        assert_eq!(d.natural, (40, 20));
        assert_eq!(&d.frames[0].buffer().as_raw()[..4], &[0, 0, 255, 255]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
