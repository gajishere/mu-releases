//! Things that open and close by height: child sessions in the rail, suggested tasks. The content
//! is measured where it is drawn, so a caller only says whether it should be open.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

use gpui_kit::{
    Bounds, Div, IntoElement, ParentElement as _, Pixels, Styled as _, div, prelude::FluentBuilder as _, px,
};

use crate::ui::motion::{MotionSpec, bounds_capture_canvas, fluid_pane_ease};

/// The side panels' time (`MotionSpec::drawer_duration`), with their curve.
const FOLD_MS: f32 = 500.;

/// `ScalarTrack` does most of its way in the first frames: right for a hover, a jump for a height.
#[derive(Default)]
struct Track {
    start: Option<Instant>,
    from: f32,
    to: f32,
}

impl Track {
    fn sample(&self, now: Instant) -> f32 {
        let Some(start) = self.start else { return self.to };
        let t = now.saturating_duration_since(start).as_secs_f32() * 1000. / FOLD_MS;
        if t >= 1. { self.to } else { self.from + (self.to - self.from) * fluid_pane_ease(t) }
    }
}

#[derive(Default)]
struct Fold {
    track: Track,
    natural: Rc<Cell<Option<Bounds<Pixels>>>>,
}

#[derive(Default)]
pub struct Folds(HashMap<String, Fold>);

impl Folds {
    /// How open `key` is now (0 to 1), heading for `open`. A key seen for the first time is already there.
    pub fn sample(&mut self, key: &str, open: bool, now: Instant, motion: MotionSpec) -> f32 {
        let to = if open { 1. } else { 0. };
        let track = match self.0.get_mut(key) {
            Some(f) => &mut f.track,
            None => {
                let new = Fold { track: Track { to, ..Track::default() }, ..Fold::default() };
                &mut self.0.entry(key.to_string()).or_insert(new).track
            }
        };
        if track.to != to {
            *track = Track { start: Some(now), from: track.sample(now), to };
        }
        if motion.is_reduced() {
            track.start = None;
        }
        track.sample(now)
    }

    /// Something new: it opens from nothing.
    pub fn enter(&mut self, key: &str, now: Instant, motion: MotionSpec) {
        let track = Track { start: (!motion.is_reduced()).then_some(now), from: 0., to: 1. };
        self.0.insert(key.to_string(), Fold { track, ..Fold::default() });
    }

    pub fn is_animating(&self, now: Instant, motion: MotionSpec) -> bool {
        !motion.is_reduced()
            && self.0.values().any(|f| f.track.start.is_some_and(|s| now.saturating_duration_since(s).as_secs_f32() * 1000. < FOLD_MS))
    }

    pub fn forget(&mut self, key: &str) {
        self.0.remove(key);
    }

    /// `content` cut to the part of its own height that is open. Call `sample` for `t` first.
    pub fn wrap(&self, key: &str, t: f32, content: impl IntoElement) -> Div {
        let natural = self.0.get(key).map(|f| f.natural.clone()).unwrap_or_default();
        let height = natural.get().map_or(0., |b| f32::from(b.size.height));
        div()
            .w_full()
            .flex_shrink_0()
            .when(t < 1., |d| d.overflow_hidden().h(px(height * t)).opacity(t))
            .child(div().relative().w_full().child(bounds_capture_canvas(natural)).child(content))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AnimationFeel;
    use std::time::Duration;

    #[test]
    fn folds_open_close_and_stay_still_when_instant() {
        let (fluid, instant) = (MotionSpec::new(AnimationFeel::Fluid, false), MotionSpec::new(AnimationFeel::Instant, false));
        let t0 = Instant::now();
        let (mid, end) = (t0 + Duration::from_millis(40), t0 + Duration::from_millis(600));
        assert_eq!(fluid.drawer_duration().as_secs_f32() * 1000., FOLD_MS);
        let mut f = Folds::default();
        assert_eq!(f.sample("a", true, t0, fluid), 1., "what was there already doesn't open again");
        assert!(!f.is_animating(t0, fluid));
        f.sample("a", false, t0, fluid);
        let half = f.sample("a", false, mid, fluid);
        assert!(half > 0. && half < 1. && f.is_animating(mid, fluid));
        assert_eq!(f.sample("a", false, end, fluid), 0.);
        f.enter("b", t0, fluid);
        assert_eq!(f.sample("b", true, t0, fluid), 0.);
        assert_eq!(f.sample("b", true, end, fluid), 1.);
        f.enter("c", t0, instant);
        assert_eq!((f.sample("c", true, t0, instant), f.sample("c", false, t0, instant)), (1., 0.));
        assert!(!f.is_animating(t0, instant));
    }
}
