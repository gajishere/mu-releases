// Added for mu, see the root Cargo.toml.
use crate::{Modifiers, Point, ScrollDelta, ScrollEvent, ScrollSource};
use std::time::Duration;

/// Higher is quicker. A wheel notch is as good as done after 0.18 s, as in Chromium.
const SPEED: f32 = 26.;

/// Spreads the jump of a wheel notch over the frames that follow it, in lines.
/// The motion starts and ends softly, and another notch carries on at the speed it already has.
#[derive(Default)]
pub struct WheelGlide {
    left: Point<f32>,
    velocity: Point<f32>,
    /// Those of the last notch.
    pub modifiers: Modifiers,
}

impl WheelGlide {
    /// The lines to glide over, unless the event is better passed on as it is: touchpads and fine wheels already
    /// send small steps, a wheel set to scroll by page asks for a huge one, and Ctrl or Alt mean something else.
    pub fn lines(event: &ScrollEvent) -> Option<Point<f32>> {
        let ScrollDelta::Lines(lines) = event.delta else { return None };
        let m = event.modifiers;
        let notch = (1. ..=100.).contains(&lines.x.abs().max(lines.y.abs()));
        (notch && event.source == ScrollSource::Pointer && !(m.control || m.alt || m.platform)).then_some(lines)
    }

    /// Whether there is anything left to scroll.
    pub fn is_moving(&self) -> bool {
        self.left != Point::default()
    }

    /// Adds a notch. Turning around drops what was left of the other direction.
    pub fn push(&mut self, lines: Point<f32>, modifiers: Modifiers) {
        for (left, velocity, new) in [
            (&mut self.left.x, &mut self.velocity.x, lines.x),
            (&mut self.left.y, &mut self.velocity.y, lines.y),
        ] {
            if *left * new < 0. {
                (*left, *velocity) = (0., 0.);
            }
            *left += new;
        }
        self.modifiers = modifiers;
    }

    /// How far to scroll after `passed` more time.
    pub fn step(&mut self, passed: Duration) -> Point<f32> {
        let t = passed.as_secs_f32().min(0.05);
        // A critically damped spring towards nothing left.
        let axis = |left: &mut f32, velocity: &mut f32| {
            let before = *left;
            let c = *velocity + SPEED * before;
            let fade = (-SPEED * t).exp();
            *left = (before + c * t) * fade;
            *velocity = (*velocity - SPEED * c * t) * fade;
            if left.abs() < 0.02 || *left * before < 0. {
                (*left, *velocity) = (0., 0.);
            }
            before - *left
        };
        Point {
            x: axis(&mut self.left.x, &mut self.velocity.x),
            y: axis(&mut self.left.y, &mut self.velocity.y),
        }
    }
}
