//! Undo and redo in the Studio. A drag, or typing without a pause, is one step.

use std::rc::Rc;
use std::time::{Duration, Instant};

use super::document::ThemeDocument;

const STEPS: usize = 200;
const PAUSE: Duration = Duration::from_millis(900);

#[derive(Debug, Clone, Default)]
pub struct History {
    past: Vec<Rc<ThemeDocument>>,
    future: Vec<Rc<ThemeDocument>>,
    /// The control being dragged or typed into, and when it last changed something.
    open: Option<(String, Instant)>,
}

impl History {
    /// Call with the state before a change. `what` names the control; the same one again within a
    /// moment continues its step.
    pub fn note(&mut self, before: &Rc<ThemeDocument>, what: &str, now: Instant) {
        self.future.clear();
        let goes_on = self.open.as_ref().is_some_and(|(k, t)| k == what && now.duration_since(*t) < PAUSE);
        self.open = Some((what.into(), now));
        if goes_on {
            return;
        }
        self.past.push(before.clone());
        if self.past.len() > STEPS {
            self.past.remove(0);
        }
    }

    /// The mouse button is up: the next change is a step of its own.
    pub fn finish(&mut self) {
        self.open = None;
    }

    /// The last step becomes part of the one before it.
    pub fn merge_last(&mut self) {
        if self.past.len() > 1 {
            self.past.pop();
        }
        self.open = None;
    }

    pub fn undo(&mut self, now: &Rc<ThemeDocument>) -> Option<Rc<ThemeDocument>> {
        self.open = None;
        let back = self.past.pop()?;
        self.future.push(now.clone());
        Some(back)
    }

    pub fn redo(&mut self, now: &Rc<ThemeDocument>) -> Option<Rc<ThemeDocument>> {
        self.open = None;
        let next = self.future.pop()?;
        self.past.push(now.clone());
        Some(next)
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(name: &str) -> Rc<ThemeDocument> {
        Rc::new(ThemeDocument { name: name.into(), ..Default::default() })
    }

    #[test]
    fn a_drag_is_one_step() {
        let (mut h, t) = (History::default(), Instant::now());
        for i in 0..50 {
            h.note(&doc(&i.to_string()), "blur", t + Duration::from_millis(16 * i));
        }
        assert_eq!(h.undo(&doc("50")).unwrap().name, "0");
        assert!(!h.can_undo());
        assert_eq!(h.redo(&doc("0")).unwrap().name, "50");
        assert!(!h.can_redo() && h.can_undo());
    }

    #[test]
    fn another_control_a_pause_or_a_new_press_starts_a_new_step() {
        let (mut h, t) = (History::default(), Instant::now());
        h.note(&doc("a"), "blur", t);
        h.note(&doc("b"), "zoom", t);
        h.note(&doc("c"), "zoom", t + Duration::from_secs(2));
        h.finish();
        h.note(&doc("d"), "zoom", t + Duration::from_secs(2));
        let back: Vec<_> = std::iter::from_fn(|| h.undo(&doc("x"))).map(|d| d.name.clone()).collect();
        assert_eq!(back, ["d", "c", "b", "a"]);
    }

    #[test]
    fn a_new_change_ends_the_way_forward() {
        let (mut h, t) = (History::default(), Instant::now());
        h.note(&doc("a"), "x", t);
        h.undo(&doc("b"));
        h.note(&doc("a"), "y", t);
        assert!(!h.can_redo());
    }
}
