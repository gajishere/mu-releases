//! Pixel pictures (the cat) as squares, and the cat's hop. Shared by mu and its installer.

use gpui_kit::{ParentElement as _, Styled as _, div, px, rgb};

/// A square is a whole number of screen pixels, or thin gaps show between the rows.
pub fn whole(unit: f32, scale: f32) -> f32 {
    (unit * scale).round().max(1.) / scale
}

/// `rows` of letters, runs of one colour drawn as one. `(row number, letters)`.
pub fn draw<'a>(
    rows: impl Iterator<Item = (usize, &'a [u8])>,
    (w, h): (usize, usize),
    unit: f32,
    colour: impl Fn(u8) -> Option<u32>,
) -> gpui_kit::Div {
    let mut el = div().relative().flex_shrink_0().w(px(w as f32 * unit)).h(px(h as f32 * unit));
    for (y, row) in rows {
        let mut x = 0;
        while x < row.len() {
            let n = row[x..].iter().take_while(|c| **c == row[x]).count();
            if let Some(c) = colour(row[x]) {
                el = el.child(div().absolute().left(px(x as f32 * unit)).top(px(y as f32 * unit)).w(px(n as f32 * unit)).h(px(unit)).bg(rgb(c)));
            }
            x += n;
        }
    }
    el
}

/// Where a hop is at `t` (0..1): how far along, and how high (0..1).
pub fn hop(t: f32) -> (f32, f32) {
    let t = t.clamp(0., 1.);
    (t * t * (3. - 2. * t), 4. * t * (1. - t))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_hop_starts_and_lands_on_the_ground() {
        assert_eq!(super::hop(0.), (0., 0.));
        assert_eq!(super::hop(1.), (1., 0.));
        assert_eq!(super::hop(0.5), (0.5, 1.));
        assert_eq!(super::hop(7.), (1., 0.));
    }
}
