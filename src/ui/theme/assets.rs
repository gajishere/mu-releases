//! The pictures of themes. Each is stored once under a name made from its content, so a theme never
//! holds a path. What comes in is decoded and saved again, which also drops where and when it was taken.

use std::io::Cursor;
use std::path::{Path, PathBuf};

use image::{DynamicImage, ImageFormat, ImageReader, RgbaImage};

pub const MAX_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_SIDE: u32 = 16_384;
pub const MAX_PIXELS: u64 = 120_000_000;
/// Larger pictures are kept at this size; it covers a 5K screen.
const KEEP_SIDE: u32 = 5120;

/// Pictures of the ready-made themes.
const BUILT_IN: &[(&str, &[u8])] = &[
    ("mu-after-hours.jpg", include_bytes!("../../../assets/themes/after-hours.jpg")),
    ("mu-sakura.jpg", include_bytes!("../../../assets/themes/sakura.jpg")),
    ("mu-solar.jpg", include_bytes!("../../../assets/themes/solar.jpg")),
    ("mu-workshop.jpg", include_bytes!("../../../assets/themes/workshop.jpg")),
];

pub fn dir() -> PathBuf {
    crate::config::MuConfig::config_dir().join("theme-pictures")
}

pub fn is_built_in(name: &str) -> bool {
    BUILT_IN.iter().any(|(n, _)| *n == name)
}

/// `<letters, digits, dashes>.png` or `.jpg`: nothing that could leave the folder.
pub fn is_name(name: &str) -> bool {
    let Some((stem, "png" | "jpg")) = name.rsplit_once('.') else { return false };
    (1..=64).contains(&stem.len()) && stem.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub fn bytes(name: &str) -> Option<Vec<u8>> {
    if let Some((_, data)) = BUILT_IN.iter().find(|(n, _)| *n == name) {
        return Some(data.to_vec());
    }
    is_name(name).then(|| std::fs::read(dir().join(name)).ok()).flatten()
}

pub fn exists(name: &str) -> bool {
    is_built_in(name) || (is_name(name) && dir().join(name).is_file())
}

/// Reads a picture of an allowed kind and size. The kind is taken from the content, never the name.
pub fn decode(data: &[u8]) -> Result<DynamicImage, String> {
    if data.len() as u64 > MAX_BYTES {
        return Err("The picture is larger than 64 MB.".into());
    }
    let format = image::guess_format(data).map_err(|_| "This is not a PNG, JPEG, WebP or BMP picture.".to_string())?;
    if !matches!(format, ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP | ImageFormat::Bmp) {
        return Err("mu takes PNG, JPEG, WebP and BMP pictures.".into());
    }
    let broken = |_| "The picture is damaged.".to_string();
    let mut limits = image::Limits::default();
    (limits.max_image_width, limits.max_image_height) = (Some(MAX_SIDE), Some(MAX_SIDE));
    limits.max_alloc = Some(MAX_PIXELS * 8);
    let mut reader = ImageReader::with_format(Cursor::new(data), format);
    reader.limits(limits);
    use image::ImageDecoder as _;
    let mut decoder = reader.into_decoder().map_err(broken)?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE || w as u64 * h as u64 > MAX_PIXELS {
        return Err(format!("The picture is too large ({w} x {h})."));
    }
    let turn = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(decoder).map_err(broken)?;
    img.apply_orientation(turn);
    Ok(img)
}

/// Encodes a picture without anything but its pixels. `(extension, bytes)`
fn clean(img: DynamicImage) -> Result<(&'static str, Vec<u8>), String> {
    let img = if img.width().max(img.height()) > KEEP_SIDE {
        img.resize(KEEP_SIDE, KEEP_SIDE, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    let mut out = Cursor::new(Vec::new());
    let see_through = img.color().has_alpha() && img.to_rgba8().pixels().any(|p| p.0[3] < 255);
    let small = img.width() as u64 * (img.height() as u64) < 300_000;
    let failed = |e: image::ImageError| format!("The picture could not be saved: {e}");
    if see_through || small {
        img.to_rgba8().write_to(&mut out, ImageFormat::Png).map_err(failed)?;
        return Ok(("png", out.into_inner()));
    }
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 92).encode_image(&img.to_rgb8()).map_err(failed)?;
    Ok(("jpg", out.into_inner()))
}

pub fn add_bytes(data: &[u8]) -> Result<String, String> {
    let (ext, data) = clean(decode(data)?)?;
    let name = format!("{}.{ext}", &blake3::hash(&data).to_hex()[..32]);
    keep(&name, &data)?;
    Ok(name)
}

/// Stores a picture that was cleaned before (a theme file being brought in).
pub fn keep(name: &str, data: &[u8]) -> Result<(), String> {
    if !is_name(name) {
        return Err("The picture has a name mu does not take.".into());
    }
    let path = dir().join(name);
    if is_built_in(name) || path.is_file() {
        return Ok(());
    }
    std::fs::create_dir_all(dir()).and_then(|()| Ok(crate::storage::atomic_write(&path, data).map_err(std::io::Error::other)?)).map_err(|e| format!("The picture could not be saved: {e}"))
}

pub fn add(path: &Path) -> Result<String, String> {
    let size = std::fs::metadata(path).map_err(|_| "The picture could not be opened.".to_string())?.len();
    if size > MAX_BYTES {
        return Err("The picture is larger than 64 MB.".into());
    }
    add_bytes(&std::fs::read(path).map_err(|_| "The picture could not be opened.".to_string())?)
}

pub fn load(name: &str) -> Option<RgbaImage> {
    decode(&bytes(name)?).ok().map(DynamicImage::into_rgba8)
}

/// Pictures no theme uses any more. Only files under names mu gives are ever touched.
pub fn sweep(used: &std::collections::BTreeSet<String>) {
    let Ok(files) = std::fs::read_dir(dir()) else { return };
    for file in files.flatten() {
        let name = file.file_name().to_string_lossy().into_owned();
        let old = file.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|a| a.as_secs() > 24 * 3600));
        if is_name(&name) && name.len() == 36 && old && !used.contains(&name) {
            let _ = std::fs::remove_file(file.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_never_leave_the_folder() {
        for bad in ["", ".png", "a", "a.svg", "../a.png", "a/b.png", "a\\b.png", "A.png", "c:a.png", "a.png.exe"] {
            assert!(!is_name(bad), "{bad}");
        }
        assert!(is_name("mu-solar.jpg") && is_name("0123abcd.png"));
    }

    #[test]
    fn pictures_are_checked_by_content() {
        let mut png = Cursor::new(Vec::new());
        RgbaImage::from_pixel(3, 2, image::Rgba([1, 2, 3, 128])).write_to(&mut png, ImageFormat::Png).unwrap();
        let img = decode(png.get_ref()).unwrap();
        assert_eq!((img.width(), clean(img).unwrap().0), (3, "png"));
        assert!(decode(b"GIF89a....").is_err());
        assert!(decode(b"<svg/>").is_err());
        assert!(decode(&png.get_ref()[..20]).is_err());
        for (name, data) in BUILT_IN {
            assert!(is_name(name) && decode(data).is_ok(), "{name}");
        }
    }
}
