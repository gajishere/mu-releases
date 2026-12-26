//! Draws a background into a picture, away from the screen's thread. The result is a normal texture,
//! so a still window costs nothing however many effects are on.

use std::sync::{Arc, Mutex};

use gpui_kit::Rgba;
use image::RgbaImage;

use super::document::{Backdrop, Fit, Paint};
use crate::ui::palette::{from_oklab, oklab, relative_luminance};

/// Longest side drawn; a larger screen shows it enlarged.
const MAX_SIDE: f32 = 2560.;
/// The blurred copy behind frosted panels is this much smaller.
const SOFT: u32 = 8;

pub struct Painted {
    /// BGRA, as the screen takes it.
    pub sharp: RgbaImage,
    pub soft: RgbaImage,
    /// Among the darkest and the lightest spots, to check text against.
    pub dark: Rgba,
    pub light: Rgba,
    /// The picture was asked for but is gone or damaged.
    pub missing: bool,
}

type Loaded = Mutex<Vec<(String, Arc<RgbaImage>)>>;

/// The last two files, so that dragging a slider does not read them again.
fn source(name: &str) -> Option<Arc<RgbaImage>> {
    static LAST: Loaded = Mutex::new(Vec::new());
    if let Some((_, img)) = LAST.lock().ok()?.iter().find(|(n, _)| n == name) {
        return Some(img.clone());
    }
    let img = Arc::new(super::assets::load(name)?);
    let mut last = LAST.lock().ok()?;
    last.insert(0, (name.into(), img.clone()));
    last.truncate(2);
    Some(img)
}

fn bytes(c: Rgba) -> [f32; 3] {
    [c.r * 255., c.g * 255., c.b * 255.]
}

fn over(back: [f32; 3], c: [f32; 3], a: f32) -> [f32; 3] {
    std::array::from_fn(|i| back[i] + (c[i] - back[i]) * a)
}

/// A steady value from 0 to 1 for a pixel.
fn speck(x: u32, y: u32) -> f32 {
    let mut h = x.wrapping_mul(0x9E37_79B1) ^ y.wrapping_mul(0x85EB_CA77);
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    ((h ^ (h >> 13)) & 0xffff) as f32 / 65535.
}

/// Runs `each(row, pixels)` over the rows of a picture on a few threads.
fn rows(img: &mut RgbaImage, each: impl Fn(u32, &mut [u8]) + Sync) {
    let (w, h) = img.dimensions();
    let threads = if w * h < 60_000 { 1 } else { std::thread::available_parallelism().map_or(2, |n| n.get().clamp(1, 6)) };
    let part = (h as usize).div_ceil(threads).max(1);
    let row = w as usize * 4;
    std::thread::scope(|s| {
        for (i, chunk) in (**img).chunks_mut(part * row).enumerate() {
            let each = &each;
            s.spawn(move || {
                for (j, line) in chunk.chunks_exact_mut(row).enumerate() {
                    each((i * part + j) as u32, line);
                }
            });
        }
    });
}

/// Where the picture goes: size and corner of one copy, in output pixels.
fn placed(b: &Backdrop, img: (f32, f32), out: (f32, f32), px: f32) -> (f32, f32, f32, f32) {
    let ((iw, ih), (w, h), zoom) = (img, out, b.zoom / 100.);
    let (dw, dh) = match b.fit {
        Fit::Cover => {
            let k = (w / iw).max(h / ih) * zoom;
            (iw * k, ih * k)
        }
        Fit::Contain => {
            let k = (w / iw).min(h / ih) * zoom;
            (iw * k, ih * k)
        }
        Fit::Stretch => (w * zoom, h * zoom),
        Fit::Tile | Fit::Original => (iw * px * zoom, ih * px * zoom),
    };
    (dw, dh, (w - dw) * b.focus_x / 100., (h - dh) * b.focus_y / 100.)
}

/// Draws `b` for a window of `w` x `h` logical px at `scale` over the theme's background color.
pub fn paint(b: &Backdrop, base: Rgba, w: f32, h: f32, scale: f32) -> Painted {
    let effects = b.vignette > 0. || b.grain > 0.;
    let flat = b.paint == Paint::Solid && !effects;
    let full = (w.max(h) * scale).max(1.);
    // A blurred picture holds no detail, so it is drawn smaller.
    let shrink = if b.blur >= 4. { (b.blur / 5.).clamp(1., 6.) } else { 1. };
    let k = if flat { 4. / w.max(h) } else { scale * (MAX_SIDE / full).min(1.) / shrink };
    let (ow, oh) = (((w * k).round() as u32).max(2), ((h * k).round() as u32).max(2));
    let mut out = RgbaImage::new(ow, oh);
    let base = bytes(base);

    let mut missing = false;
    let picture = (b.paint == Paint::Picture)
        .then(|| b.picture.as_deref().and_then(source))
        .inspect(|p| missing = p.is_none() && b.picture.is_some())
        .flatten()
        .map(|img| {
            let place = placed(b, (img.width() as f32, img.height() as f32), (ow as f32, oh as f32), k);
            // Shrunk properly first; reading single pixels of a large photo would flicker.
            let (dw, dh) = (place.0.ceil().max(1.) as u32, place.1.ceil().max(1.) as u32);
            let img = if dw < img.width() * 3 / 4 { Arc::new(image::imageops::thumbnail(&*img, dw, dh.max(1))) } else { img };
            (img, place)
        });
    let ramp: Vec<[f32; 3]> = {
        let stops = b.ordered();
        let lab: Vec<_> = stops.iter().map(|s| (s.at, oklab(s.color.rgba()), s.color.alpha())).collect();
        (0..=512)
            .map(|i| {
                let t = i as f32 / 512.;
                let j = lab.partition_point(|s| s.0 <= t);
                let (lo, hi) = (&lab[j.saturating_sub(1)], &lab[j.min(lab.len() - 1)]);
                let f = if hi.0 > lo.0 { ((t - lo.0) / (hi.0 - lo.0)).clamp(0., 1.) } else { 0. };
                let c = from_oklab(std::array::from_fn(|n| lo.1[n] + (hi.1[n] - lo.1[n]) * f));
                over(base, bytes(c), lo.2 + (hi.2 - lo.2) * f)
            })
            .collect()
    };
    let plain = over(base, bytes(b.color.rgba()), b.color.alpha());
    let ink = (bytes(b.ink.rgba()), b.ink.alpha());
    let tint = bytes(b.tint.rgba());
    let (light, contrast, colorful) = (b.brightness * 1.2, 1. + b.contrast / 100., 1. + b.saturation / 100.);
    let adjusted = light != 0. || contrast != 1. || colorful != 1.;
    let (sin, cos) = (b.angle.to_radians().sin(), b.angle.to_radians().cos());
    let (fw, fh) = (ow as f32, oh as f32);
    let along = (fw * sin).abs() + (fh * cos).abs();

    rows(&mut out, |y, line| {
        for (x, px) in line.chunks_exact_mut(4).enumerate() {
            let x = x as u32;
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let mut c = match b.paint {
                Paint::Solid => plain,
                Paint::Linear | Paint::Radial => {
                    let t = if b.paint == Paint::Linear {
                        ((fx - fw / 2.) * sin - (fy - fh / 2.) * cos) / along.max(1.) + 0.5
                    } else {
                        let (dx, dy) = (fx - fw * b.center_x / 100., fy - fh * b.center_y / 100.);
                        dx.hypot(dy) / (fw.max(fh) * b.reach / 100.)
                    };
                    let mut c = ramp[(t.clamp(0., 1.) * 512.) as usize];
                    // Less than one step of noise hides the bands of an 8 bit screen.
                    let n = speck(x, y) - 0.5;
                    c.iter_mut().for_each(|v| *v += n);
                    c
                }
                Paint::Grid | Paint::Dots => {
                    let (step, thick) = ((b.size * k).max(2.), (b.thickness * k).max(1.));
                    let (mx, my) = (fx.rem_euclid(step), fy.rem_euclid(step));
                    let cover = if b.paint == Paint::Grid {
                        let edge = |m: f32| (thick - (m - 0.5)).clamp(0., 1.);
                        edge(mx).max(edge(my))
                    } else {
                        let d = (mx - step / 2.).hypot(my - step / 2.);
                        (thick - d + 0.5).clamp(0., 1.)
                    };
                    over(plain, ink.0, ink.1 * cover)
                }
                Paint::Noise => {
                    let cell = (b.thickness * k).max(1.);
                    over(plain, ink.0, ink.1 * speck((fx / cell) as u32, (fy / cell) as u32))
                }
                Paint::Picture => match &picture {
                    None => plain,
                    Some((img, (dw, dh, left, top))) => {
                        let (mut u, mut v) = ((fx - left) / dw, (fy - top) / dh);
                        if b.fit == Fit::Tile {
                            (u, v) = (u.rem_euclid(1.), v.rem_euclid(1.));
                        }
                        if (0. ..=1.).contains(&u) && (0. ..=1.).contains(&v) {
                            u = if b.flip_x { 1. - u } else { u };
                            v = if b.flip_y { 1. - v } else { v };
                            let (c, a) = sample(img, u, v);
                            over(plain, c, a)
                        } else {
                            plain
                        }
                    }
                },
            };
            if adjusted {
                let grey = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
                c = c.map(|v| ((grey + (v - grey) * colorful) - 127.5) * contrast + 127.5 + light);
            }
            c = over(c, tint, b.tint_strength / 100.);
            c = over(base, c, b.opacity / 100.);
            put(px, c);
        }
    });
    if b.blur > 0. && !flat {
        blur(&mut out, b.blur * k);
    }
    if effects || b.scrim > 0. {
        rows(&mut out, |y, line| {
            for (x, px) in line.chunks_exact_mut(4).enumerate() {
                let mut c = [px[2] as f32, px[1] as f32, px[0] as f32];
                if b.vignette > 0. {
                    let (dx, dy) = ((x as f32 + 0.5) / fw - 0.5, (y as f32 + 0.5) / fh - 0.5);
                    let d = ((dx * dx + dy * dy).sqrt() / 0.707).powi(2);
                    c = c.map(|v| v * (1. - d * b.vignette / 110.));
                }
                if b.grain > 0. {
                    let n = (speck(x as u32, y) - 0.5) * b.grain * 0.8;
                    c = c.map(|v| v + n);
                }
                put(px, over(c, base, b.scrim / 100.));
            }
        });
    }

    let (sw, sh) = ((ow / SOFT).max(2), (oh / SOFT).max(2));
    let mut soft = if flat { out.clone() } else { image::imageops::thumbnail(&out, sw, sh) };
    if !flat {
        blur(&mut soft, 22. * k / SOFT as f32);
    }
    let (dark, light) = extremes(&out);
    Painted { sharp: out, soft, dark, light, missing }
}

fn put(px: &mut [u8], c: [f32; 3]) {
    let b = |v: f32| v.round().clamp(0., 255.) as u8;
    px.copy_from_slice(&[b(c[2]), b(c[1]), b(c[0]), 255]);
}

/// Color and transparency between the four pixels around a spot.
fn sample(img: &RgbaImage, u: f32, v: f32) -> ([f32; 3], f32) {
    let (w, h) = img.dimensions();
    let (x, y) = ((u * w as f32 - 0.5).max(0.), (v * h as f32 - 0.5).max(0.));
    let (x0, y0) = ((x as u32).min(w - 1), (y as u32).min(h - 1));
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (fx, fy) = (x.fract(), y.fract());
    let mut c = [0.; 4];
    for (px, k) in [
        (img.get_pixel(x0, y0), (1. - fx) * (1. - fy)),
        (img.get_pixel(x1, y0), fx * (1. - fy)),
        (img.get_pixel(x0, y1), (1. - fx) * fy),
        (img.get_pixel(x1, y1), fx * fy),
    ] {
        (0..4).for_each(|i| c[i] += px.0[i] as f32 * k);
    }
    ([c[0], c[1], c[2]], c[3] / 255.)
}

/// Three box blurs, which look like a Gaussian one.
fn blur(img: &mut RgbaImage, radius: f32) {
    let r = (radius * 0.6).round() as i32;
    if r < 1 {
        return;
    }
    for _ in 0..3 {
        pass(img, r);
        let mut turned = image::imageops::rotate90(img);
        pass(&mut turned, r);
        *img = image::imageops::rotate270(&turned);
    }
}

fn pass(img: &mut RgbaImage, r: i32) {
    let w = img.width() as i32;
    rows(img, |_, line| {
        let old = line.to_vec();
        let at = |x: i32, c: usize| old[(x.clamp(0, w - 1) * 4) as usize + c] as i32;
        for c in 0..3 {
            let mut sum: i32 = (-r..=r).map(|x| at(x, c)).sum();
            for x in 0..w {
                line[(x * 4) as usize + c] = (sum / (2 * r + 1)) as u8;
                sum += at(x + r + 1, c) - at(x - r, c);
            }
        }
    });
}

/// The darkest and lightest spots of the size of a few letters, without the outermost 2 %.
fn extremes(img: &RgbaImage) -> (Rgba, Rgba) {
    let small = image::imageops::thumbnail(img, img.width().min(160), img.height().min(90));
    let mut spots: Vec<(f32, Rgba)> = small
        .pixels()
        .map(|p| {
            let c = Rgba { r: p.0[2] as f32 / 255., g: p.0[1] as f32 / 255., b: p.0[0] as f32 / 255., a: 1. };
            (relative_luminance(c), c)
        })
        .collect();
    spots.sort_by(|a, b| a.0.total_cmp(&b.0));
    let cut = spots.len() / 50;
    (spots[cut].1, spots[spots.len() - 1 - cut].1)
}

#[cfg(test)]
mod tests {
    use super::super::document::Stop;
    use super::super::tokens::Color;
    use super::*;
    use gpui_kit::rgb;

    fn at(p: &Painted, x: f32, y: f32) -> [u8; 3] {
        let (w, h) = p.sharp.dimensions();
        let c = p.sharp.get_pixel((x * (w - 1) as f32) as u32, (y * (h - 1) as f32) as u32).0;
        [c[2], c[1], c[0]]
    }

    #[test]
    fn gradients_run_where_they_should() {
        let mut b = Backdrop {
            paint: Paint::Linear,
            angle: 180.,
            stops: vec![Stop { at: 1., color: Color::rgb(0xffffff) }, Stop { at: 0., color: Color::rgb(0x000000) }],
            ..Default::default()
        };
        let p = paint(&b, rgb(0), 200., 100., 1.);
        assert!(at(&p, 0.5, 0.)[0] < 12 && at(&p, 0.5, 1.)[0] > 240, "180 degrees runs down");
        assert!(relative_luminance(p.dark) < 0.05 && relative_luminance(p.light) > 0.8);
        (b.paint, b.center_x, b.center_y) = (Paint::Radial, 0., 0.);
        let p = paint(&b, rgb(0), 200., 100., 1.);
        assert!(at(&p, 0., 0.)[0] < 12 && at(&p, 1., 1.)[0] > 240);
    }

    #[test]
    fn a_picture_is_placed_as_asked() {
        let b = |fit, zoom, x| Backdrop { fit, zoom, focus_x: x, ..Default::default() };
        assert_eq!(placed(&b(Fit::Cover, 100., 0.), (100., 100.), (200., 100.), 1.), (200., 200., 0., -50.));
        assert_eq!(placed(&b(Fit::Contain, 100., 100.), (100., 100.), (200., 100.), 1.), (100., 100., 100., 0.));
        assert_eq!(placed(&b(Fit::Stretch, 200., 50.), (100., 100.), (200., 100.), 1.), (400., 200., -100., -50.));
        assert_eq!(placed(&b(Fit::Original, 100., 50.), (100., 100.), (200., 100.), 1.5), (150., 150., 25., -25.));
    }

    #[test]
    fn a_lost_picture_leaves_a_plain_color() {
        let b = Backdrop { paint: Paint::Picture, picture: Some("0000.png".into()), color: Color::rgb(0x204060), ..Default::default() };
        let p = paint(&b, rgb(0), 64., 64., 1.);
        assert!(p.missing);
        assert_eq!(at(&p, 0.5, 0.5), [0x20, 0x40, 0x60]);
    }

    #[test]
    fn a_large_window_is_quick_enough_to_drag_a_slider() {
        let b = Backdrop { paint: Paint::Picture, picture: Some("mu-solar.jpg".into()), blur: 20., grain: 10., vignette: 30., ..Default::default() };
        paint(&b, rgb(0), 2560., 1440., 1.);
        let t = std::time::Instant::now();
        let p = paint(&b, rgb(0), 2560., 1440., 1.);
        assert!(!p.missing);
        assert!(t.elapsed().as_millis() < 1500, "{:?}", t.elapsed());
    }
}
