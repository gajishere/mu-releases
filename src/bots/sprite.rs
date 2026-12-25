//! The cat's frames (`assets/bots/cat.txt`, drawn by `make-cat.py`) and its coats.

use std::sync::LazyLock;
use std::time::Duration;

pub struct Sprites {
    pub w: usize,
    pub h: usize,
    anims: Vec<(String, Vec<(u32, Vec<u8>)>)>,
}

pub static CAT: LazyLock<Sprites> = LazyLock::new(|| parse(include_str!("../../assets/bots/cat.txt")));

fn parse(text: &str) -> Sprites {
    let mut lines = text.lines();
    let mut size = lines.next().unwrap_or("1 1").split(' ').filter_map(|n| n.parse().ok());
    let (w, h) = (size.next().unwrap_or(1), size.next().unwrap_or(1));
    let mut anims: Vec<(String, Vec<(u32, Vec<u8>)>)> = vec![];
    for line in lines {
        if let Some((name, ms)) = line.strip_prefix('@').and_then(|l| l.split_once(' ')) {
            if anims.last().is_none_or(|(n, _)| n != name) {
                anims.push((name.to_string(), vec![]));
            }
            anims.last_mut().unwrap().1.push((ms.parse().unwrap_or(200), Vec::with_capacity(w * h)));
        } else if let Some((_, px)) = anims.last_mut().and_then(|(_, f)| f.last_mut()) {
            px.extend_from_slice(line.as_bytes());
        }
    }
    Sprites { w, h, anims }
}

impl Sprites {
    /// (milliseconds, letters) of frame `i`, wrapping around.
    pub fn frame(&self, anim: &str, i: usize) -> (u32, &[u8]) {
        let frames = &self.anims.iter().find(|(n, _)| n == anim).unwrap_or(&self.anims[0]).1;
        let (ms, px) = &frames[i % frames.len()];
        (*ms, px)
    }
    pub fn len(&self, anim: &str) -> usize {
        self.anims.iter().find(|(n, _)| n == anim).map_or(1, |(_, f)| f.len())
    }
}

/// Where the head starts when the cat has breathed in.
pub const HEAD_TOP: usize = 9;

impl Sprites {
    /// The row the head starts at and its 16 rows of 20 letters, without the tail that comes up beside it.
    pub fn face(&self, anim: &str, i: usize) -> (usize, Vec<Vec<u8>>) {
        let (_, px) = self.frame(anim, i);
        let row = |y: usize| &px[y * self.w + 7..][..20];
        let top = (HEAD_TOP..self.h - 16).find(|y| row(*y).contains(&b'o')).unwrap_or(HEAD_TOP);
        let mut rows: Vec<Vec<u8>> = (top..top + 16).map(|y| row(y).to_vec()).collect();
        rows[14][18..].fill(b'.');
        rows[15][17..].fill(b'.');
        (top, rows)
    }
}

/// What a cat with nothing to do shows after `t`, and how long until that changes. `nth` keeps two cats apart.
pub fn at_rest(t: Duration, nth: usize) -> ((&'static str, usize), Duration) {
    play(&["idle", "idle", "yawn", "idle", "idle", "wash"], t + Duration::from_millis(7300) * nth as u32)
}

/// The frame of these animations, one after the other and over again, after `t`, and how long it stays.
pub fn play(anims: &[&'static str], t: Duration) -> ((&'static str, usize), Duration) {
    let frames = || anims.iter().flat_map(|a| (0..CAT.len(a)).map(|i| (*a, i, u64::from(CAT.frame(a, i).0))));
    let mut left = t.as_millis() as u64 % frames().map(|f| f.2).sum::<u64>();
    for (anim, i, ms) in frames() {
        if left < ms {
            return ((anim, i), Duration::from_millis(ms - left));
        }
        left -= ms;
    }
    unreachable!("the rest of a division is smaller than the sum")
}

/// id, name, then the colours of `o f s w p n e`.
pub const COATS: &[(&str, &str, [u32; 7])] = &[
    ("mu", "Ivory", [0x2a2430, 0xf4f1ea, 0xd9d3c8, 0xffffff, 0xe9e3d8, 0xff6f8a, 0xff4d6d]),
    ("ginger", "Ginger", [0x3a1f18, 0xf2a154, 0xd97a2f, 0xfff1dc, 0xf2a154, 0xff8f8f, 0x58b368]),
    ("smoke", "Smoke", [0x1d2230, 0x8f9bb0, 0x66718a, 0xdfe5ee, 0x8f9bb0, 0xff9aa9, 0xffd166]),
    ("tux", "Tuxedo", [0x0d0d13, 0x3a3a48, 0x2d2d39, 0xffffff, 0xffffff, 0xff8fa3, 0x7ee081]),
    ("siam", "Siamese", [0x2b1d1a, 0xf3e3c8, 0xdfc7a2, 0xfff7e8, 0x6b4a3c, 0xe79a94, 0x5aa9ff]),
];

/// 0xRRGGBB of a letter, `None` for see-through.
pub fn colour(coat: &str, letter: u8) -> Option<u32> {
    let own = COATS.iter().find(|c| c.0 == coat).unwrap_or(&COATS[0]).2;
    if let Some(i) = b"ofswpne".iter().position(|l| *l == letter) {
        return Some(own[i]);
    }
    Some(match letter {
        b'h' => 0xffffff,
        b'k' => 0x1b1620,
        b'l' => 0x565869,
        b'g' => 0x7ee081,
        b'y' => 0xffd166,
        b'r' => 0xff4d6d,
        b'z' => 0x9fb4ff,
        b'b' => 0x6cc5ff,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_face_is_the_same_on_both_sides() {
        let (_, px) = CAT.frame("idle", 0);
        for y in 9..25 {
            let row = &px[y * CAT.w + 7..][..20];
            assert!(row.iter().eq(row.iter().rev()), "row {y}: {}", String::from_utf8_lossy(row));
        }
    }

    #[test]
    fn a_resting_cat_blinks_yawns_and_washes_without_its_tail_in_the_face() {
        let (mut t, mut seen) = (Duration::ZERO, std::collections::HashSet::new());
        while t < Duration::from_secs(60) {
            let ((anim, i), next) = at_rest(t, 1);
            assert!(!next.is_zero());
            let (top, rows) = CAT.face(anim, i);
            assert!((HEAD_TOP..=HEAD_TOP + 2).contains(&top), "{anim} {i}: {top}");
            assert!(anim == "wash" || rows.iter().all(|r| r.iter().eq(r.iter().rev())), "{anim} {i}");
            seen.insert((anim, i));
            t += next;
        }
        assert_eq!(seen.len(), CAT.len("idle") + CAT.len("yawn") + CAT.len("wash"));
    }

    #[test]
    fn every_frame_is_complete_and_every_letter_has_a_colour() {
        for name in ["sleep", "idle", "watch", "work", "ask", "done", "sad", "drag", "pet", "yawn", "wash"] {
            assert!(CAT.anims.iter().any(|(n, _)| n == name), "{name}");
            for i in 0..CAT.len(name) {
                let (ms, px) = CAT.frame(name, i);
                assert_eq!(px.len(), CAT.w * CAT.h, "{name} {i}");
                assert!(ms >= 100);
                assert!(px.iter().all(|c| *c == b'.' || colour("mu", *c).is_some()), "{name} {i}");
            }
        }
    }
}
