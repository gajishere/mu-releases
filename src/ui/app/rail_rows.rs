//! The rows of the session list. gpui's `uniform_list` for rows of a few different heights: it takes
//! the height of all of them in the scroll area around it and builds the ones that can be seen.

use std::cell::Cell;
use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, Context, Element, ElementId, Entity, FocusHandle, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, ParentElement as _, Pixels, Style, Styled as _, Window, div, point,
    px, relative, size,
};

use super::MuApp;
use crate::ui::palette::OledPalette;

/// Built above and below what can be seen.
const MARGIN_PX: f32 = 32.;

pub(super) enum RailItem {
    Heading { text: &'static str, pinned: bool, count: usize },
    Row(RailRow),
}

pub(super) struct RailRow {
    /// In `MuApp::sessions`.
    pub idx: usize,
    pub child: bool,
    pub joins_below: bool,
    /// How many sessions are listed under this one, folded away or not.
    pub kids: usize,
    pub fold_button: bool,
    pub kids_wait: bool,
    pub kids_run: bool,
    /// Taller than its kind: it is being renamed, or its title has several lines.
    pub odd: bool,
    /// How far a child is folded open, how far a parent's arrow is turned, how selected it looks.
    pub shown_t: f32,
    pub turn_t: f32,
    pub selected_t: f32,
}

/// What every row needs to know of the list.
pub(super) struct RailLook {
    pub p: OledPalette,
    pub rad: Pixels,
    pub searching: bool,
    /// The sliding highlight has no place yet: the active row paints its own.
    pub unmeasured: bool,
}

/// The heights of one frame.
struct Heights {
    heading: Pixels,
    parent: Pixels,
    /// With the gap above it, which folds along.
    child: Pixels,
    group_gap: Pixels,
    item_gap: Pixels,
}

/// Top and bottom of each item. `odd` has the heights of the items that differ from their kind. It adds
/// up whole pixels of the screen, as the layout does: thousands of rows then end where they should.
fn place(items: &[RailItem], h: &Heights, odd: impl Fn(usize) -> Option<Pixels>, scale: f32) -> Vec<(Pixels, Pixels)> {
    let device = |v: Pixels| (f32::from(v) * scale).round();
    let mut y = 0.;
    let spots = items.iter().enumerate().map(|(at, item)| {
        let (gap, height) = match item {
            RailItem::Heading { .. } => (if at == 0 { px(0.) } else { h.group_gap }, odd(at).unwrap_or(h.heading)),
            RailItem::Row(r) if r.child => (px(0.), odd(at).unwrap_or(h.child) * r.shown_t),
            RailItem::Row(_) => (h.item_gap, odd(at).unwrap_or(h.parent)),
        };
        let top = y + device(gap);
        y = top + device(height);
        (px(top / scale), px(y / scale))
    });
    spots.collect()
}

/// The items that reach into `from..to`.
fn in_view(spots: &[(Pixels, Pixels)], from: Pixels, to: Pixels) -> Range<usize> {
    let first = spots.partition_point(|s| s.1 <= from);
    first..spots.partition_point(|s| s.0 < to).max(first)
}

/// The Tab key walks from fold button to fold button, on screen or not. So the ones it can reach next
/// are always built: the first, the last, and the focused one with its neighbors. `stops` are the
/// rows with a button.
fn next_stops(stops: &[usize], focused: Option<usize>) -> Vec<usize> {
    let near = |at: usize| [at.checked_sub(1), Some(at), Some(at + 1)];
    let focused = focused.and_then(|f| stops.binary_search(&f).ok()).map(near).into_iter().flatten();
    let ends = [Some(0), stops.len().checked_sub(1)];
    ends.into_iter().chain(focused).flatten().filter_map(|at| stops.get(at).copied()).collect()
}

pub(super) struct RailRows {
    app: Entity<MuApp>,
    items: Vec<RailItem>,
    look: RailLook,
    /// Where the active row is, drawn or not: the highlight slides there.
    active_cell: Rc<Cell<Option<Bounds<Pixels>>>>,
    spots: Vec<(Pixels, Pixels)>,
}

impl RailRows {
    pub(super) fn new(
        app: Entity<MuApp>,
        items: Vec<RailItem>,
        look: RailLook,
        active_cell: Rc<Cell<Option<Bounds<Pixels>>>>,
    ) -> Self {
        Self { app, items, look, active_cell, spots: Vec::new() }
    }

    fn build(&self, at: usize, cx: &mut App) -> AnyElement {
        self.app.update(cx, |app, cx| match &self.items[at] {
            RailItem::Heading { text, pinned, count } => {
                app.render_rail_heading(text, *pinned, *count, &self.look.p).into_any_element()
            }
            RailItem::Row(row) => app.render_rail_row(row, &self.look, cx),
        })
    }

    /// The rows out of view that have to be there all the same.
    fn kept(&self, window: &Window, cx: &App) -> Vec<usize> {
        let app = self.app.read(cx);
        let rows = || self.items.iter().enumerate().filter_map(|(at, i)| if let RailItem::Row(r) = i { Some((at, r)) } else { None });
        let id = |r: &RailRow| app.sessions[r.idx].id.as_str();
        // A row under the pointer has to hear that it left, the rename field keeps the keyboard.
        let held: HashSet<&str> = app
            .fluid_controls
            .held()
            .filter_map(|key| key.strip_prefix("sess-"))
            .map(|key| key.strip_prefix("pin-").unwrap_or(key))
            .chain(app.renaming_session.as_deref())
            .collect();
        let mut kept: Vec<usize> = if held.is_empty() {
            Vec::new()
        } else {
            rows().filter(|(_, r)| held.contains(id(r))).map(|(at, _)| at).collect()
        };
        let stops: Vec<usize> = rows().filter(|(_, r)| r.fold_button).map(|(at, _)| at).collect();
        if window.is_a11y_active() {
            // A screen reader is told of every button.
            kept.extend(stops);
            return kept;
        }
        let focus = app.fold_focus.borrow();
        let focused = focus.iter().find(|(_, h)| h.is_focused(window)).map(|(id, _)| id.as_str());
        let focused = focused.and_then(|f| rows().find(|(_, r)| id(r) == f)).map(|(at, _)| at);
        kept.extend(next_stops(&stops, focused));
        kept
    }
}

impl MuApp {
    /// The focus of a parent's fold button. It is kept here so that the list can tell which row has it.
    pub(super) fn fold_focus(&self, session_id: &str, cx: &mut Context<Self>) -> FocusHandle {
        let mut all = self.fold_focus.borrow_mut();
        all.entry(session_id.to_string()).or_insert_with(|| cx.focus_handle()).clone().tab_index(0).tab_stop(true)
    }
}

impl Element for RailRows {
    type RequestLayoutState = ();
    type PrepaintState = Vec<AnyElement>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        // Every row is one line cut to the width, so any width gives the height.
        let space = size(AvailableSpace::Definite(px(240.)), AvailableSpace::MinContent);
        let mut measure = |at: usize| self.build(at, cx).layout_as_root(space, window, cx).height;
        let (mut heading, mut parent, mut child) = (None, None, None);
        let mut odd = Vec::new();
        for (at, item) in self.items.iter().enumerate() {
            let kind = match item {
                // The counter makes that heading taller at some text sizes.
                RailItem::Heading { pinned: true, .. } | RailItem::Row(RailRow { odd: true, .. }) => {
                    odd.push((at, measure(at)));
                    continue;
                }
                RailItem::Heading { .. } => &mut heading,
                RailItem::Row(r) if r.child => &mut child,
                RailItem::Row(_) => &mut parent,
            };
            kind.get_or_insert_with(|| measure(at));
        }
        let metrics = self.app.read(cx).density_metrics();
        let heights = Heights {
            heading: heading.unwrap_or_default(),
            parent: parent.unwrap_or_default(),
            child: child.unwrap_or_default(),
            // The layout puts every length on whole pixels of the screen, 2 px at 125 % is 1.6.
            group_gap: window.pixel_snap(px(metrics.session_group_gap)),
            item_gap: window.pixel_snap(px(metrics.session_item_gap)),
        };
        self.spots = place(&self.items, &heights, |at| odd.iter().find(|o| o.0 == at).map(|o| o.1), window.scale_factor());
        let mut style = Style { flex_shrink: 0., ..Style::default() };
        style.size.width = relative(1.).into();
        style.size.height = self.spots.last().map_or(px(0.), |s| s.1).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        let mask = window.content_mask().bounds;
        let view = in_view(&self.spots, mask.top() - bounds.top() - px(MARGIN_PX), mask.bottom() - bounds.top() + px(MARGIN_PX));
        let mut rows = self.kept(window, cx);
        rows.extend(view);
        rows.sort_unstable();
        rows.dedup();

        let (active, metrics) = {
            let app = self.app.read(cx);
            (app.active_session_idx, app.density_metrics())
        };
        let active = self.items.iter().position(|i| matches!(i, RailItem::Row(r) if r.idx == active));
        if let Some((at, RailItem::Row(row))) = active.map(|at| (at, &self.items[at])) {
            let (top, bottom) = self.spots[at];
            let mut place = Bounds::new(bounds.origin + point(px(0.), top), size(bounds.size.width, bottom - top));
            if row.child {
                let inset = window.pixel_snap_point(super::session_rail::child_inset(&metrics));
                let full = if row.shown_t > 0. { (bottom - top) / row.shown_t } else { px(0.) };
                place.origin += inset;
                place.size = size(bounds.size.width - inset.x, full - inset.y);
            }
            self.active_cell.set(Some(place));
        }

        let space = size(AvailableSpace::Definite(bounds.size.width), AvailableSpace::MinContent);
        let drawn = rows.iter().map(|&at| {
            let (top, bottom) = self.spots[at];
            let mut el = self.build(at, cx);
            if let RailItem::Row(RailRow { shown_t, .. }) = self.items[at]
                && shown_t < 1.
            {
                el = div().w_full().h(bottom - top).overflow_hidden().opacity(shown_t).child(el).into_any_element();
            }
            el.prepaint_as_root(bounds.origin + point(px(0.), top), space, window, cx);
            el
        });
        let drawn = drawn.collect();
        let app = self.app.read(cx);
        let ids: HashSet<&str> = rows
            .iter()
            .filter_map(|&at| if let RailItem::Row(r) = &self.items[at] { Some(app.sessions[r.idx].id.as_str()) } else { None })
            .collect();
        app.fold_focus.borrow_mut().retain(|id, _| ids.contains(id.as_str()));
        drawn
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        drawn: &mut Vec<AnyElement>,
        window: &mut Window,
        cx: &mut App,
    ) {
        for el in drawn {
            el.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(child: bool, shown_t: f32) -> RailItem {
        RailItem::Row(RailRow {
            idx: 0,
            child,
            joins_below: false,
            kids: 0,
            fold_button: false,
            kids_wait: false,
            kids_run: false,
            odd: false,
            shown_t,
            turn_t: 1.,
            selected_t: 0.,
        })
    }

    #[test]
    fn rows_stand_where_a_column_would_put_them() {
        let heading = || RailItem::Heading { text: "Today", pinned: false, count: 0 };
        let items = [heading(), row(false, 1.), row(true, 1.), row(true, 0.5), row(false, 1.), heading(), row(false, 1.)];
        let h = Heights { heading: px(20.), parent: px(60.), child: px(34.), group_gap: px(8.), item_gap: px(4.) };
        let spots = place(&items, &h, |at| (at == 4).then_some(px(64.)), 1.);
        let want = [(0., 20.), (24., 84.), (84., 118.), (118., 135.), (139., 203.), (211., 231.), (235., 295.)];
        assert_eq!(spots, want.map(|(a, b)| (px(a), px(b))));

        // At 125 %, 3,000 rows of 41.6 px (52 pixels of the screen) end at 124,800, not near it.
        let many: Vec<_> = (0..3000).map(|_| row(true, 1.)).collect();
        assert_eq!(place(&many, &Heights { child: px(41.6), ..h }, |_| None, 1.25).last().unwrap().1, px(124800.));

        assert_eq!(in_view(&spots, px(-32.), px(1000.)), 0..7);
        assert_eq!(in_view(&spots, px(84.), px(139.)), 2..4, "what only touches the edge is out");
        assert_eq!(in_view(&spots, px(83.), px(140.)), 1..5);
        assert_eq!(in_view(&spots, px(400.), px(900.)), 7..7);
        assert_eq!(in_view(&spots, px(-900.), px(-400.)), 0..0);
        assert_eq!(in_view(&[], px(0.), px(100.)), 0..0);
    }

    /// Tab from any fold button reaches the one after it, and entering the list from either side
    /// reaches its first or last one, wherever the list is scrolled to.
    #[test]
    fn tab_finds_every_fold_button() {
        let stops = [1, 5, 9, 14, 20, 31, 40];
        for start in 0..45 {
            let view = start..(start + 6).min(45);
            let built = |focused| {
                let mut v = next_stops(&stops, focused);
                v.extend(stops.iter().copied().filter(|s| view.contains(s)));
                v.sort_unstable();
                v.dedup();
                v
            };
            let v = built(None);
            assert_eq!((v.first(), v.last()), (Some(&1), Some(&40)));
            for (at, &stop) in stops.iter().enumerate() {
                let v = built(Some(stop));
                let here = v.iter().position(|s| *s == stop).unwrap();
                assert_eq!(v.get(here + 1), stops.get(at + 1));
                assert_eq!(here.checked_sub(1).map(|i| v[i]), at.checked_sub(1).map(|i| stops[i]));
            }
        }
        assert!(next_stops(&[], None).is_empty());
    }
}
