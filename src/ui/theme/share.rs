//! `.mutheme` files: a zip with `manifest.json`, `theme.json`, `preview.webp` and `assets/`.
//! Files come from strangers, so everything is read into memory and checked before anything is kept.
//! The zip is read here rather than with a crate because crates quietly take double entries.

use std::collections::BTreeMap;
use std::io::{Read as _, Write as _};

use serde::{Deserialize, Serialize};

use super::assets;
use super::document::{Paint, SCHEMA, ThemeDocument};

pub const MAX_FILE: usize = 96 * 1024 * 1024;
const MAX_ENTRIES: usize = 16;
const MAX_ENTRY: u64 = 48 * 1024 * 1024;
const MAX_TOTAL: u64 = 160 * 1024 * 1024;
/// The first mu that can read these files.
const MIN_MU: &str = "0.6.0";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Manifest {
    format: u32,
    min_mu: String,
    name: String,
    #[serde(default)]
    author: String,
    #[serde(default)]
    license: String,
    /// File name in `assets/` and its size, so a missing or added file is noticed.
    #[serde(default)]
    assets: BTreeMap<String, u64>,
}

/// A theme somebody is about to take in. Nothing is stored yet.
#[derive(Debug, Clone)]
pub struct Import {
    pub doc: ThemeDocument,
    pub pictures: BTreeMap<String, Vec<u8>>,
    /// What does not work here or was left out.
    pub warnings: Vec<String>,
    pub bytes: usize,
}

pub fn write(doc: &ThemeDocument, preview: Vec<u8>) -> Result<Vec<u8>, String> {
    let mut doc = doc.clone();
    // Only pictures that are used travel along.
    doc.backgrounds.values_mut().filter(|b| b.paint != Paint::Picture).for_each(|b| b.picture = None);
    let mut files = Vec::new();
    let mut inventory = BTreeMap::new();
    for name in doc.pictures() {
        let data = assets::bytes(&name).ok_or("A picture of this theme is missing, so it can't be shared yet. Choose the picture again.")?;
        inventory.insert(name.clone(), data.len() as u64);
        files.push((format!("assets/{name}"), data));
    }
    let manifest = Manifest {
        format: SCHEMA,
        min_mu: MIN_MU.into(),
        name: doc.name.clone(),
        author: doc.author.clone(),
        license: doc.license.clone(),
        assets: inventory,
    };
    let manifest = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    files.insert(0, ("manifest.json".into(), manifest));
    files.insert(1, ("theme.json".into(), doc.to_json().into_bytes()));
    files.insert(2, ("preview.webp".into(), preview));
    zip(&files)
}

pub fn read(data: &[u8]) -> Result<Import, String> {
    let files = unzip(data)?;
    let get = |name: &str| files.get(name).ok_or(format!("The theme file has no {name}."));
    let manifest: Manifest = serde_json::from_slice(get("manifest.json")?).map_err(|_| "The theme's manifest is damaged.".to_string())?;
    if manifest.format == 0 || manifest.format > SCHEMA || newer(&manifest.min_mu, env!("CARGO_PKG_VERSION")) {
        let v: String = manifest.min_mu.chars().filter(|c| c.is_ascii_digit() || *c == '.').take(12).collect();
        return Err(format!("This theme needs mu {v} or newer."));
    }
    let text = std::str::from_utf8(get("theme.json")?).map_err(|_| "The theme file is damaged.".to_string())?;
    let (mut doc, left_out) = ThemeDocument::read(text)?;
    if doc.name.is_empty() {
        doc.name = "Imported theme".into();
    }
    let mut warnings = Vec::new();
    if !left_out.is_empty() {
        warnings.push(format!("{} value{} this mu does not know {} left out.", left_out.len(), if left_out.len() == 1 { "" } else { "s" }, if left_out.len() == 1 { "was" } else { "were" }));
    }
    let preview = get("preview.webp")?;
    let size = image::ImageReader::with_format(std::io::Cursor::new(preview), image::ImageFormat::WebP).into_dimensions();
    if !size.is_ok_and(|(w, h)| w <= 2048 && h <= 2048) {
        return Err("The theme's preview picture is damaged or too large.".into());
    }
    let mut pictures = BTreeMap::new();
    for (path, data) in &files {
        if matches!(path.as_str(), "manifest.json" | "theme.json" | "preview.webp") {
            continue;
        }
        let name = path.strip_prefix("assets/").filter(|n| assets::is_name(n)).ok_or("The theme holds a file mu does not take.")?;
        if manifest.assets.get(name) != Some(&(data.len() as u64)) {
            return Err("The theme's list of pictures does not match its pictures.".into());
        }
        let format = image::guess_format(data).map_err(|_| "A picture of the theme is damaged.".to_string())?;
        let said = if name.ends_with(".png") { image::ImageFormat::Png } else { image::ImageFormat::Jpeg };
        if format != said {
            return Err("A picture of the theme is not what its name says.".into());
        }
        assets::decode(data)?;
        pictures.insert(name.to_string(), data.clone());
    }
    if manifest.assets.keys().any(|n| !pictures.contains_key(n)) {
        return Err("A picture of the theme is missing.".into());
    }
    // Under a name of mu's own making, so a file can't take the place of another picture.
    let mut kept = BTreeMap::new();
    let mut renamed = BTreeMap::new();
    for (name, data) in pictures {
        if assets::is_built_in(&name) {
            renamed.insert(name.clone(), name);
            continue;
        }
        let ext = &name[name.len() - 3..];
        let own = format!("{}.{ext}", &blake3::hash(&data).to_hex()[..32]);
        renamed.insert(name, own.clone());
        kept.insert(own, data);
    }
    for b in doc.backgrounds.values_mut() {
        b.picture = b.picture.take().and_then(|n| renamed.get(&n).cloned().or_else(|| assets::is_built_in(&n).then_some(n)));
        if b.paint == Paint::Picture && b.picture.is_none() {
            warnings.push("A background picture is missing; its color is used.".into());
        }
    }
    Ok(Import { doc, pictures: kept, warnings, bytes: data.len() })
}

/// `a` is a later version than `b`.
fn newer(a: &str, b: &str) -> bool {
    let parts = |v: &str| -> Vec<u32> { v.split(['.', '-']).take(3).map(|p| p.parse().unwrap_or(u32::MAX)).collect() };
    parts(a) > parts(b)
}

// ---------------------------------------------------------------- zip

fn crc(data: &[u8]) -> u32 {
    let mut c = flate2::Crc::new();
    c.update(data);
    c.sum()
}

fn zip(files: &[(String, Vec<u8>)]) -> Result<Vec<u8>, String> {
    let (mut out, mut index) = (Vec::new(), Vec::new());
    for (name, data) in files {
        // Pictures are packed already.
        let packed = if name.ends_with(".json") {
            let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
            z.write_all(data).and_then(|()| z.finish()).map_err(|e| e.to_string())?
        } else {
            data.clone()
        };
        let method: u16 = if name.ends_with(".json") { 8 } else { 0 };
        let at = out.len() as u32;
        let mut head = Vec::new();
        head.extend(20u16.to_le_bytes());
        head.extend(0u16.to_le_bytes());
        head.extend(method.to_le_bytes());
        // No time stamp: the file says nothing about when it was made.
        head.extend([0, 0, 0x21, 0]);
        head.extend(crc(data).to_le_bytes());
        head.extend((packed.len() as u32).to_le_bytes());
        head.extend((data.len() as u32).to_le_bytes());
        head.extend((name.len() as u16).to_le_bytes());
        head.extend(0u16.to_le_bytes());
        out.extend(0x0403_4b50u32.to_le_bytes());
        out.extend(&head);
        out.extend(name.as_bytes());
        out.extend(&packed);
        index.extend(0x0201_4b50u32.to_le_bytes());
        index.extend(20u16.to_le_bytes());
        index.extend(&head);
        index.extend([0; 10]);
        index.extend(at.to_le_bytes());
        index.extend(name.as_bytes());
    }
    let (start, len, n) = (out.len() as u32, index.len() as u32, files.len() as u16);
    out.extend(index);
    out.extend(0x0605_4b50u32.to_le_bytes());
    out.extend([0; 4]);
    out.extend(n.to_le_bytes());
    out.extend(n.to_le_bytes());
    out.extend(len.to_le_bytes());
    out.extend(start.to_le_bytes());
    out.extend([0; 2]);
    if out.len() > MAX_FILE { Err("The theme is too large to share.".into()) } else { Ok(out) }
}

fn unzip(data: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let bad = || "This is not a mu theme file, or it is damaged.".to_string();
    if data.len() > MAX_FILE {
        return Err("The theme file is too large.".into());
    }
    let u16_at = |i: usize| data.get(i..i + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize).ok_or_else(bad);
    let u32_at = |i: usize| data.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize).ok_or_else(bad);
    // The index's end may be followed by a comment.
    let end = (0..=data.len().saturating_sub(22).min(66_000))
        .map(|back| data.len().saturating_sub(22) - back)
        .find(|&i| u32_at(i) == Ok(0x0605_4b50) && u16_at(i + 20) == Ok(data.len() - i - 22))
        .ok_or_else(bad)?;
    let (count, start) = (u16_at(end + 10)?, u32_at(end + 16)?);
    if count == 0 || count > MAX_ENTRIES || u16_at(end + 4)? != 0 || u16_at(end + 8)? != count {
        return Err("The theme file holds too many or too few files.".into());
    }
    let (mut files, mut at, mut total) = (BTreeMap::new(), start, 0u64);
    for _ in 0..count {
        if u32_at(at)? != 0x0201_4b50 {
            return Err(bad());
        }
        let (flags, method, sum) = (u16_at(at + 8)?, u16_at(at + 10)?, u32_at(at + 16)? as u32);
        let (packed, size) = (u32_at(at + 20)?, u32_at(at + 24)?);
        let (name_len, extra, comment) = (u16_at(at + 28)?, u16_at(at + 30)?, u16_at(at + 32)?);
        let (attributes, local) = (u32_at(at + 38)?, u32_at(at + 42)?);
        let name = data.get(at + 46..at + 46 + name_len).and_then(|n| std::str::from_utf8(n).ok()).ok_or_else(bad)?;
        at += 46 + name_len + extra + comment;
        let kind = (attributes >> 28) & 0xf;
        let safe = !name.is_empty()
            && name.len() < 100
            && !name.starts_with('/')
            && !name.contains(['\\', ':', '\0'])
            && name.split('/').all(|p| !p.is_empty() && p != "." && p != "..");
        if !safe || !matches!(kind, 0 | 8) {
            return Err("The theme file holds a file mu does not take.".into());
        }
        total += size as u64;
        if size as u64 > MAX_ENTRY || total > MAX_TOTAL {
            return Err("The theme is too large.".into());
        }
        if flags & 1 != 0 || !matches!(method, 0 | 8) || u32_at(local)? != 0x0403_4b50 {
            return Err(bad());
        }
        // Both places that name the file must agree.
        let (local_name, local_extra) = (u16_at(local + 26)?, u16_at(local + 28)?);
        if data.get(local + 30..local + 30 + local_name) != Some(name.as_bytes()) {
            return Err(bad());
        }
        let body = local + 30 + local_name + local_extra;
        let body = data.get(body..body.checked_add(packed).ok_or_else(bad)?).ok_or_else(bad)?;
        let mut out = Vec::new();
        if method == 0 {
            out.extend_from_slice(body);
        } else {
            // One byte more than promised is enough to know that it lies about its size.
            flate2::read::DeflateDecoder::new(body).take(size as u64 + 1).read_to_end(&mut out).map_err(|_| bad())?;
        }
        if out.len() != size || crc(&out) != sum {
            return Err(bad());
        }
        if files.insert(name.to_string(), out).is_some() {
            return Err("The theme file holds the same file twice.".into());
        }
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::super::document::{Backdrop, Place};
    use super::super::tokens::{Area, Color, Role, Token, Value};
    use super::*;

    fn webp() -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(4, 4).write_to(&mut out, image::ImageFormat::WebP).unwrap();
        out.into_inner()
    }

    fn theme() -> ThemeDocument {
        let mut d = ThemeDocument { name: "Dusk".into(), ..Default::default() };
        d.tokens.insert(Token(Area::App, Role::Text), Value::Color(Color::rgb(0xf0e0d0)));
        d.backgrounds.insert(Place::App, Backdrop { paint: Paint::Picture, picture: Some("mu-solar.jpg".into()), ..Default::default() });
        d
    }

    #[test]
    fn a_theme_travels_whole() {
        let file = write(&theme(), webp()).unwrap();
        let back = read(&file).unwrap();
        assert_eq!((back.doc, back.warnings.len()), (theme(), 0));
        let text = String::from_utf8_lossy(&file);
        assert!(!text.contains("Users") && !text.contains(":\\"));
    }

    fn files(change: impl FnOnce(&mut Vec<(String, Vec<u8>)>)) -> Result<Import, String> {
        let mut list: Vec<_> = unzip(&write(&theme(), webp()).unwrap()).unwrap().into_iter().collect();
        change(&mut list);
        read(&zip(&list).unwrap())
    }

    #[test]
    fn bad_files_are_refused() {
        assert!(files(|_| {}).is_ok());
        for name in ["../evil.png", "/etc/x.png", "assets/../../x.png", "C:x.png", "assets\\x.png", "run.js", "assets/x.exe", "assets/x.svg"] {
            assert!(files(|f| f.push((name.into(), vec![1]))).is_err(), "{name}");
        }
        assert!(files(|f| f.push(f[0].clone())).unwrap_err().contains("twice"));
        assert!(files(|f| f.retain(|x| x.0 != "assets/mu-solar.jpg")).unwrap_err().contains("missing"));
        assert!(files(|f| (0..20).for_each(|i| f.push((format!("assets/{i}.png"), vec![])))).unwrap_err().contains("too many"));
        assert!(files(|f| f.iter_mut().filter(|x| x.0.starts_with("assets")).for_each(|x| x.1 = webp())).is_err());
        let of = |key: &str, with: serde_json::Value| {
            files(|f| {
                let m = f.iter_mut().find(|x| x.0 == "manifest.json").unwrap();
                let mut v: serde_json::Value = serde_json::from_slice(&m.1).unwrap();
                v[key] = with;
                m.1 = serde_json::to_vec(&v).unwrap();
            })
        };
        assert!(of("min_mu", "99.0.0".into()).unwrap_err().contains("99.0.0"));
        assert!(of("format", 7.into()).is_err());
        let whole = write(&theme(), webp()).unwrap();
        for cut in [0, 10, 40, whole.len() / 2, whole.len() - 1] {
            assert!(read(&whole[..cut]).is_err());
        }
    }

    #[test]
    fn a_file_that_grows_beyond_its_word_is_refused() {
        // A megabyte of zeros that claims to be ten bytes.
        let mut z = zip(&[("theme.json".into(), vec![0; 1 << 20])]).unwrap();
        let i = z.windows(4).rposition(|w| w == 0x0201_4b50u32.to_le_bytes()).unwrap();
        z[i + 24..i + 28].copy_from_slice(&10u32.to_le_bytes());
        assert!(unzip(&z).is_err());
        z[i + 24..i + 28].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(unzip(&z).unwrap_err().contains("large"));
    }

    #[test]
    fn versions_compare_by_number() {
        assert!(newer("0.10.0", "0.9.9") && newer("1.0.0", "0.6.0") && !newer("0.6.0", "0.6.0") && !newer("0.5.11", "0.6.0"));
        assert!(newer("x", "0.6.0"));
    }
}
