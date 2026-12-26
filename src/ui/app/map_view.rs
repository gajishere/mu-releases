//! Code maps: the card an answer shows for a `mu_map` block, and the full-size view of one.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::{
    Bounds, MouseDownEvent, MouseMoveEvent, PathBuilder, Pixels, Point, Rgba, ScrollEvent, bounds,
    component::tooltip::Tooltip, fill, point, size,
};

use super::chat_actions::{PathRef, parse_path_ref, project_file};
use super::*;
use crate::code_map::{CodeMap, Edge, Kind, Layout, NAME_SIZE, NODE_H, parse, short_name};
use crate::ui::a11y::a11y_button;
use crate::ui::primitives::{ButtonVariant, action_button};

/// How long a map's files count as looked up.
const FILES_TTL: Duration = Duration::from_secs(30);
/// Smallest the diagram is drawn in a card; a wider one scrolls sideways.
const CARD_MIN_SCALE: f32 = 0.6;
const CARD_PAD: f32 = 16.0;
/// Narrower than this a step's explanation goes under its name.
const CARD_STACK_W: f32 = 480.0;
const NAME_COL_MAX: f32 = 220.0;
const LIST_W: f32 = 340.0;
/// Narrower than this the full-size view shows the diagram alone.
const LIST_MIN_VIEW_W: f32 = 860.0;
const ZOOM: std::ops::RangeInclusive<f32> = 0.3..=2.5;

/// The code a step names.
#[derive(Debug, Clone, PartialEq)]
struct StepFile {
    /// `path:line` as written.
    at: String,
    /// File in the project and the line to show; none when there is no such file.
    open: Option<(String, Option<u32>)>,
    /// What is wrong with it, in words for the user.
    problem: Option<String>,
}

struct MapDoc {
    map: CodeMap,
    layout: Layout,
    files: Vec<Option<StepFile>>,
}

pub(crate) struct MapView {
    /// Maps already read, by project folder and text. `None`: not a map.
    docs: RefCell<HashMap<u64, (Instant, Option<Rc<MapDoc>>)>>,
    /// Width of the last painted card; every card is as wide as the transcript.
    card_w: Rc<Cell<f32>>,
    pub(super) open: bool,
    /// Kept while the view closes.
    doc: Option<Rc<MapDoc>>,
    /// `None`: whatever fits.
    zoom: Option<f32>,
    pan: (f32, f32),
    /// Where a drag began, and `pan` at that moment.
    drag: Option<(Point<Pixels>, (f32, f32))>,
    area: Rc<Cell<Bounds<Pixels>>>,
    pub(super) overlay: crate::ui::fluid_overlay::FluidOverlayState<()>,
}

impl MapView {
    pub(super) fn new() -> Self {
        Self {
            docs: RefCell::default(),
            card_w: Rc::new(Cell::new(crate::ui::layout::MAIN_COLUMN_MAX_WIDTH_PX)),
            open: false,
            doc: None,
            zoom: None,
            pan: (0.0, 0.0),
            drag: None,
            area: Rc::default(),
            overlay: crate::ui::fluid_overlay::FluidOverlayState::new(),
        }
    }

    fn doc(&self, code: &str, wd: Option<&str>) -> Option<Rc<MapDoc>> {
        let mut h = DefaultHasher::new();
        (code, wd).hash(&mut h);
        let mut docs = self.docs.borrow_mut();
        if docs.len() > 200 {
            docs.clear();
        }
        let hit = docs.entry(h.finish()).or_insert_with(|| (Instant::now(), read(code, wd)));
        if hit.1.is_some() && hit.0.elapsed() > FILES_TTL {
            *hit = (Instant::now(), read(code, wd));
        }
        hit.1.clone()
    }
}

fn read(code: &str, wd: Option<&str>) -> Option<Rc<MapDoc>> {
    let map = parse(code)?;
    let files = map.steps.iter().map(|s| Some(step_file(s.at.as_deref()?, wd?))).collect();
    Some(Rc::new(MapDoc { layout: map.layout(), map, files }))
}

/// Looks up `path:line` under `wd`. Only files of the project count.
fn step_file(at: &str, wd: &str) -> StepFile {
    let r = parse_path_ref(at).unwrap_or_else(|| {
        // A file without an extension: `Makefile:12`.
        let (path, line) = at.rsplit_once(':').unwrap_or((at, ""));
        match line.parse() {
            Ok(l) => PathRef { path: path.into(), line: Some(l), col: None },
            Err(_) => PathRef { path: at.into(), line: None, col: None },
        }
    });
    let wd = Path::new(wd);
    let file = project_file(wd, &r);
    let problem = match (&file, r.line) {
        (None, _) => Some(format!("{} is not in this project", r.path)),
        (Some(f), Some(l)) if !has_line(&wd.join(f), l) => Some(format!("{f} has no line {l}")),
        _ => None,
    };
    let line = r.line.filter(|_| problem.is_none());
    StepFile { at: at.to_string(), open: file.map(|f| (f, line)), problem }
}

fn has_line(file: &Path, line: u32) -> bool {
    let Ok(f) = std::fs::File::open(file) else { return false };
    let mut f = BufReader::new(f);
    line > 0 && (0..line).all(|_| f.skip_until(b'\n').is_ok_and(|n| n > 0))
}

fn kind_color(kind: Kind, p: &OledPalette) -> Rgba {
    let (dark, light) = match kind {
        Kind::Route => (0x4cb782, 0x1f8a5b),
        Kind::Screen => (0xf28fb5, 0xc2417c),
        Kind::Function => (0x4c9ffe, 0x2469d6),
        Kind::Class => (0xf2c94c, 0xa87400),
        Kind::Table => (0x26b5ce, 0x0b7f93),
        Kind::Job => (0xa78bfa, 0x7048d6),
        Kind::External | Kind::Other => (0x9a9aa2, 0x6b6b73),
    };
    rgb(if p.is_light { light } else { dark })
}

fn dots(step: f32, color: Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
            for i in 0..(w / step) as usize {
                for j in 0..(h / step) as usize {
                    let at = point(px((i as f32 + 0.5) * step), px((j as f32 + 0.5) * step));
                    window.paint_quad(fill(bounds(b.origin + at, size(px(1.), px(1.))), color));
                }
            }
        },
    )
    .absolute()
    .inset_0()
    .size_full()
}

fn paint_edge(e: &Edge, origin: Point<Pixels>, k: f32, color: Rgba, window: &mut Window) {
    let at = |(x, y): (f32, f32)| origin + point(px(x * k), px(y * k));
    let mut path = PathBuilder::stroke(px((1.2 * k).max(1.0)));
    path.move_to(at(e.points[0]));
    if e.back {
        // Straight pieces with rounded corners, and an arrow, since this one goes up.
        for w in e.points.windows(3) {
            let toward = |to: (f32, f32)| {
                let (dx, dy) = (to.0 - w[1].0, to.1 - w[1].1);
                let len = dx.hypot(dy).max(0.01);
                let r = (len / 2.0).min(7.0);
                (w[1].0 + dx / len * r, w[1].1 + dy / len * r)
            };
            path.line_to(at(toward(w[0])));
            path.curve_to(at(toward(w[2])), at(w[1]));
        }
        let end = e.points[e.points.len() - 1];
        path.line_to(at(end));
        path.move_to(at((end.0 - 3.5, end.1 - 5.0)));
        path.line_to(at(end));
        path.line_to(at((end.0 + 3.5, end.1 - 5.0)));
    } else {
        for w in e.points.windows(2) {
            let half = (w[0].1 + w[1].1) / 2.0;
            path.cubic_bezier_to(at(w[1]), at((w[0].0, half)), at((w[1].0, half)));
        }
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

impl MapDoc {
    /// What a step is, for its tooltip and for a screen reader.
    fn step_label(&self, i: usize) -> String {
        let s = &self.map.steps[i];
        let mut out = format!("{}. {}, {}", i + 1, s.name, s.kind.label());
        if let Some(f) = &self.files[i] {
            out.push_str(&format!(", {}", f.problem.as_ref().unwrap_or(&f.at)));
        }
        out
    }

    fn opens(&self, i: usize) -> Option<(String, Option<u32>)> {
        self.files[i].as_ref()?.open.clone()
    }

    fn problem(&self, i: usize) -> Option<&String> {
        self.files[i].as_ref()?.problem.as_ref()
    }
}

impl MuApp {
    /// The card of a `mu_map` block; `None` when the block holds no map.
    pub(super) fn render_map_card(
        &self,
        key: &str,
        code: &str,
        unfinished: bool,
        p: &OledPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let _area = crate::ui::theme::enter(crate::ui::theme::tokens::Area::Map);
        let own = self.palette();
        let p = if crate::ui::theme::active() { &own } else { p };
        let sess = self.active_session();
        let wd = sess.has_folder().then_some(sess.working_dir.as_str());
        let card = || {
            div().w_full().min_w_0().my_1().rounded(crate::ui::palette::corner(10.)).bg(p.bg_1).border_1().border_color(p.line_strong)
                .relative()
                .map(|d| crate::ui::theme::skin(d, crate::ui::theme::tokens::Area::Map))
        };
        // The text changes with every word while it is written: nothing to look up yet.
        let doc = if unfinished && parse(code).is_none() { None } else { self.map_view.doc(code, wd) };
        let Some(doc) = doc else {
            return unfinished.then(|| {
                card()
                    .px_4()
                    .py_3()
                    .text_size(self.fs(12.5))
                    .text_color(p.ink_3)
                    .child("Drawing a map…")
                    .into_any_element()
            });
        };

        let card_w = self.map_view.card_w.get();
        let full = f32::from(self.fs(100.)) / 100.;
        let room = card_w - 2. * CARD_PAD;
        let k = (room / doc.layout.w).min(full).max(CARD_MIN_SCALE);
        let fits = doc.layout.w * k <= room + 0.5;
        let probe = {
            let cell = self.map_view.card_w.clone();
            canvas(
                move |b, window, _| {
                    let w = f32::from(b.size.width);
                    if (cell.replace(w) - w).abs() > 1. {
                        window.on_next_frame(|window, _| window.refresh());
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0()
            .size_full()
        };
        let interactive = !self.has_modal_overlay_open();
        let open_doc = doc.clone();
        Some(
            card()
                .overflow_hidden()
                .flex()
                .flex_col()
                .child(
                    div().relative().w_full().child(probe).child(dots(20., p.line)).child(
                        div()
                            .id(SharedString::from(format!("map-diagram-{key}")))
                            .w_full()
                            .px(px(CARD_PAD))
                            .py(px(24.))
                            .flex()
                            .when(fits, |d| d.justify_center())
                            .when(!fits, |d| d.overflow_x_scroll())
                            .child(self.render_diagram(key, &doc, k, interactive, p, cx)),
                    ),
                )
                .child(
                    div()
                        .w_full()
                        .border_t_1()
                        .border_color(p.line)
                        .px_2()
                        .py_2()
                        .child(self.render_steps(key, &doc, card_w < CARD_STACK_W, false, interactive, p, cx)),
                )
                .child(
                    div()
                        .w_full()
                        .border_t_1()
                        .border_color(p.line)
                        .bg(p.bg_2)
                        .rounded_b(crate::ui::palette::corner(9.))
                        .px_4()
                        .py_2()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(self.fs(13.))
                                .font_medium()
                                .text_color(p.ink_1)
                                .child(doc.map.title.clone()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .text_size(self.fs(12.5))
                                .text_color(p.ink_3)
                                .child(doc.map.summary()),
                        )
                        .child(
                            self.map_button(format!("map-open-{key}"), "Open map", interactive, p)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_map(open_doc.clone(), cx);
                                })),
                        ),
                )
                .into_any_element(),
        )
    }

    pub(super) fn map_button(&self, id: String, label: &'static str, interactive: bool, p: &OledPalette) -> gpui_kit::Stateful<Div> {
        a11y_button(
            action_button(SharedString::from(id), p, ButtonVariant::Secondary, label, self.fs(12.), crate::ui::palette::corner(7.)),
            p.signal,
            label,
            interactive,
        )
    }

    /// The boxes and lines at `k` times their full size.
    fn render_diagram(
        &self,
        key: &str,
        doc: &Rc<MapDoc>,
        k: f32,
        interactive: bool,
        p: &OledPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let font = SharedString::from(self.appearance().code_font.clone());
        let l = &doc.layout;
        let edges = doc.clone();
        let mut line = p.ink_3;
        line.a = 0.6;
        div()
            .relative()
            .flex_shrink_0()
            .w(px(l.w * k))
            .h(px(l.h * k))
            .child(
                canvas(
                    |_, _, _| {},
                    move |b, _, window, _| {
                        for e in &edges.layout.edges {
                            paint_edge(e, b.origin, k, line, window);
                        }
                    },
                )
                .absolute()
                .inset_0()
                .size_full(),
            )
            .children(doc.map.steps.iter().zip(&l.nodes).enumerate().map(|(i, (s, &(x, y, w)))| {
                let label = doc.step_label(i);
                let tip = label.clone();
                let (hover, strong) = (p.hover, p.ink_3);
                div()
                    .id(SharedString::from(format!("map-box-{key}-{i}")))
                    .absolute()
                    .left(px(x * k))
                    .top(px(y * k))
                    .w(px(w * k))
                    .h(px(NODE_H * k))
                    .rounded(crate::ui::palette::corner(8. * k))
                    .bg(p.bg_2)
                    .border_1()
                    .border_color(if doc.problem(i).is_some() { p.warn_fg } else { p.line_strong })
                    .pl(px(6. * k))
                    .pr(px(9. * k))
                    .flex()
                    .items_center()
                    .child(self.step_number(i, k, p))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .pl(px(8. * k))
                            .pr(px(8. * k))
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .font_family(font.clone())
                            .text_size(crate::ui::theme::ts(NAME_SIZE * k))
                            .text_color(p.ink_1)
                            .child(short_name(&s.name)),
                    )
                    .child(div().size(px(7. * k)).flex_shrink_0().rounded(px(2. * k)).bg(kind_color(s.kind, p)))
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    // A press on a box is not the start of a drag.
                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .map(|d| match doc.opens(i) {
                        // The list has the same step as a button: one tab stop is enough.
                        Some((file, at)) if interactive => d
                            .role(Role::Button)
                            .aria_label(label)
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover).border_color(strong))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_map_file(file.clone(), at, window, cx);
                            })),
                        _ => d,
                    })
            }))
    }

    fn step_number(&self, i: usize, k: f32, p: &OledPalette) -> Div {
        div()
            .size(px(20. * k))
            .flex_shrink_0()
            .rounded(crate::ui::palette::corner(5. * k))
            .bg(p.bg_3)
            .flex()
            .items_center()
            .justify_center()
            .text_size(crate::ui::theme::ts(11. * k))
            .text_color(p.ink_2)
            .child(format!("{}", i + 1))
    }

    /// Every step in words. `stacked`: the explanation goes under the name; `files`: with the kind
    /// and place of each.
    fn render_steps(
        &self,
        key: &str,
        doc: &Rc<MapDoc>,
        stacked: bool,
        files: bool,
        interactive: bool,
        p: &OledPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let font = SharedString::from(self.appearance().code_font.clone());
        let full = f32::from(self.fs(100.)) / 100.;
        let longest = doc.map.steps.iter().map(|s| s.name.chars().count()).max().unwrap_or(0);
        let name_w = ((longest as f32 * 7.6 + 8.) * full).min(NAME_COL_MAX * full);
        let hover = p.hover;
        div().w_full().flex().flex_col().children(doc.map.steps.iter().enumerate().map(|(i, s)| {
            let note = |text: String, color: Rgba| {
                div().text_size(self.fs(12.)).text_color(color).child(text)
            };
            let row = div().id(SharedString::from(format!("map-step-{key}-{i}")));
            let row = match doc.opens(i) {
                Some((file, line)) => a11y_button(row, p.signal, doc.step_label(i), interactive)
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if interactive {
                            this.open_map_file(file.clone(), line, window, cx);
                        }
                    })),
                None => row,
            };
            row.w_full()
                .px_2()
                .py(px(5.))
                .rounded(crate::ui::palette::corner(6.))
                .flex()
                .items_start()
                .gap_2()
                .child(self.step_number(i, full, p))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .when(stacked, |d| d.flex_col().gap_0p5())
                        .when(!stacked, |d| d.gap_4())
                        .child(
                            div()
                                .when(stacked, |d| d.w_full())
                                .when(!stacked, |d| d.w(px(name_w)).flex_shrink_0())
                                .font_family(font.clone())
                                .text_size(self.fs(12.5))
                                .line_height(self.fs(20.))
                                .text_color(p.ink_1)
                                .child(s.name.clone()),
                        )
                        .child(
                            div()
                                .when(!stacked, |d| d.flex_1())
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .line_height(self.fs(20.))
                                .when(!s.does.is_empty(), |d| {
                                    d.child(
                                        div().text_size(self.fs(13.)).text_color(p.ink_2).child(s.does.clone()),
                                    )
                                })
                                // A step of a plan is no kind of code: nothing to add.
                                .when(files && (s.kind != Kind::Other || doc.files[i].is_some()), |d| {
                                    let kind = s.kind.label();
                                    let text = match &doc.files[i] {
                                        Some(f) if f.problem.is_none() => format!("{kind} · {}", f.at),
                                        _ => kind.to_string(),
                                    };
                                    d.child(note(text, p.ink_3))
                                })
                                .when_some(doc.problem(i).cloned(), |d, text| d.child(note(text, p.warn_fg))),
                        ),
                )
        }))
    }

    fn open_map(&mut self, doc: Rc<MapDoc>, cx: &mut Context<Self>) {
        if self.has_modal_overlay_open() {
            return;
        }
        let v = &mut self.map_view;
        (v.open, v.doc, v.zoom, v.pan, v.drag) = (true, Some(doc), None, (0., 0.), None);
        cx.notify();
    }

    fn open_map_file(&mut self, file: String, line: Option<u32>, window: &mut Window, cx: &mut Context<Self>) {
        self.map_view.open = false;
        self.open_file_at(file, line, window, cx);
    }

    /// Zoom that shows all of the map, never larger than full size.
    fn map_fit(&self, doc: &MapDoc) -> f32 {
        let area = self.map_view.area.get().size;
        let (w, h) = (f32::from(area.width) - 64., f32::from(area.height) - 64.);
        (w / doc.layout.w).min(h / doc.layout.h).min(1.25).max(*ZOOM.start())
    }

    /// Zooms by `factor`, keeping what is at `at` (from the middle of the area) in place.
    fn zoom_map(&mut self, factor: f32, at: (f32, f32), cx: &mut Context<Self>) {
        let Some(doc) = self.map_view.doc.clone() else { return };
        let old = self.map_view.zoom.unwrap_or_else(|| self.map_fit(&doc));
        let new = (old * factor).clamp(*ZOOM.start(), *ZOOM.end());
        let v = &mut self.map_view;
        v.pan = (at.0 - (at.0 - v.pan.0) * new / old, at.1 - (at.1 - v.pan.1) * new / old);
        v.zoom = Some(new);
        cx.notify();
    }

    pub(super) fn render_map_overlay(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let _area = crate::ui::theme::enter(crate::ui::theme::tokens::Area::Map);
        let vis = self.map_view.overlay.last_visuals();
        let doc = self.map_view.doc.clone().filter(|_| vis.visible)?;
        let p = self.palette();
        let p = &p;
        let mut dim = p.backdrop;
        dim.a *= vis.backdrop_opacity_scale;
        let k = self.map_view.zoom.unwrap_or_else(|| self.map_fit(&doc));
        let (w, h) = (doc.layout.w * k, doc.layout.h * k);
        let pan = self.map_view.pan;
        let area = self.map_view.area.clone();
        let mut kinds: Vec<Kind> = Vec::new();
        for s in &doc.map.steps {
            if s.kind != Kind::Other && !kinds.contains(&s.kind) {
                kinds.push(s.kind);
            }
        }
        let zoom_by = |factor: f32| {
            cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| this.zoom_map(factor, (0., 0.), cx))
        };
        let (zoom_out, zoom_in) = (zoom_by(1. / 1.25), zoom_by(1.25));
        let on = vis.interactive;

        let header = div()
            .w_full()
            .flex_shrink_0()
            .px_4()
            .py_2p5()
            .border_b_1()
            .border_color(p.line)
            .flex()
            .items_center()
            .gap_2()
            .child(
                div().min_w_0().truncate().text_size(self.fs(14.)).font_semibold().text_color(p.ink_1).child(doc.map.title.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .whitespace_nowrap()
                    .text_size(self.fs(12.5))
                    .text_color(p.ink_3)
                    .child(doc.map.summary()),
            )
            .child(self.map_button("map-zoom-out".into(), "−", on, p).aria_label("Zoom out").on_click(zoom_out))
            .child(
                div()
                    .w(self.fs(40.))
                    .text_center()
                    .text_size(self.fs(12.))
                    .text_color(p.ink_2)
                    .child(format!("{:.0}%", k * 100.)),
            )
            .child(self.map_button("map-zoom-in".into(), "+", on, p).aria_label("Zoom in").on_click(zoom_in))
            .child(self.map_button("map-zoom-fit".into(), "Fit", on, p).on_click(cx.listener(|this, _, _, cx| {
                (this.map_view.zoom, this.map_view.pan) = (None, (0., 0.));
                cx.notify();
            })))
            .child(self.map_button("map-close".into(), "Close", on, p).on_click(cx.listener(|this, _, window, cx| {
                this.close_overlays_with_window(window, cx);
            })));

        let stage = div()
            .id("map-stage")
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .map(|d| if self.map_view.drag.is_some() { d.cursor_grabbing() } else { d.cursor_grab() })
            .child(
                canvas(
                    move |b, window, _| {
                        // The first frame does not know how much room there is.
                        if area.replace(b).size != b.size {
                            window.on_next_frame(|window, _| window.refresh());
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0()
                .size_full(),
            )
            .child(dots(28., p.line))
            .child(
                div()
                    .absolute()
                    .left(gpui_kit::relative(0.5))
                    .top(gpui_kit::relative(0.5))
                    .ml(px(pan.0 - w / 2.))
                    .mt(px(pan.1 - h / 2.))
                    .child(self.render_diagram("full", &doc, k, on, p, cx)),
            )
            .child(
                div()
                    .absolute()
                    .left_4()
                    .bottom_3()
                    .flex()
                    .gap_3()
                    .text_size(self.fs(12.))
                    .text_color(p.ink_2)
                    .children(kinds.into_iter().map(|kind| {
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(div().size(px(7.)).rounded(px(2.)).bg(kind_color(kind, p)))
                            .child(kind.label())
                    })),
            )
            .when(on, |d| {
                d.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                        window.prevent_default();
                        this.map_view.drag = Some((ev.position, this.map_view.pan));
                        cx.notify();
                    }),
                )
                .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                    let Some((from, pan)) = this.map_view.drag else { return };
                    if ev.pressed_button != Some(MouseButton::Left) {
                        this.map_view.drag = None;
                    } else {
                        let by = ev.position - from;
                        this.map_view.pan = (pan.0 + f32::from(by.x), pan.1 + f32::from(by.y));
                    }
                    cx.notify();
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.map_view.drag = None;
                        cx.notify();
                    }),
                )
                .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                    cx.stop_propagation();
                    let dy = f32::from(ev.delta.pixel_delta(px(20.)).y);
                    let from_middle = ev.position - this.map_view.area.get().center();
                    this.zoom_map((dy * 0.002).exp(), (from_middle.x.into(), from_middle.y.into()), cx);
                }))
            });

        let with_list = self.workspace_w(window) >= LIST_MIN_VIEW_W;
        Some(
            div()
                .id("map-backdrop")
                .absolute()
                .inset_0()
                .bg(dim)
                .p(px(28.))
                .when(on, |d| {
                    d.occlude().on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            cx.stop_propagation();
                            this.close_overlays_with_window(window, cx);
                        }),
                    )
                })
                .child(
                    div()
                        .id("map-window")
                        .relative()
                        .top(px(vis.slide_y_px))
                        .opacity(vis.opacity)
                        .size_full()
                        .rounded(crate::ui::palette::corner(12.))
                        .bg(p.bg_1)
                        .border_1()
                        .border_color(p.line_strong)
                        .map(|d| crate::ui::theme::skin(d, crate::ui::theme::tokens::Area::Dialogs))
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(header)
                        .child(
                            div().flex_1().min_h_0().w_full().flex().child(stage).when(with_list, |d| {
                                d.child(
                                    div()
                                        .id("map-list")
                                        .w(px(LIST_W))
                                        .flex_shrink_0()
                                        .h_full()
                                        .overflow_y_scroll()
                                        .border_l_1()
                                        .border_color(p.line)
                                        .px_2()
                                        .py_3()
                                        .child(self.render_steps("full", &doc, true, true, on, p, cx)),
                                )
                            }),
                        ),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_point_at_real_code_or_say_what_is_wrong() {
        let wd = env!("CARGO_MANIFEST_DIR");
        let at = |s: &str| {
            let f = step_file(s, wd);
            (f.open, f.problem)
        };
        assert_eq!(at("src/main.rs:3"), (Some(("src/main.rs".into(), Some(3))), None));
        assert_eq!(at("src\\main.rs"), (Some(("src/main.rs".into(), None)), None));
        assert_eq!(at("LICENSE:2"), (Some(("LICENSE".into(), Some(2))), None));
        assert_eq!(at("src/main.rs:99999"), (Some(("src/main.rs".into(), None)), Some("src/main.rs has no line 99999".into())));
        assert_eq!(at("src/main.rs:0").1, Some("src/main.rs has no line 0".into()));
        for gone in ["src/nope.rs:1", "../mu/Cargo.toml:1", "C:/Windows/win.ini:1", "\\\\host\\share\\a.rs:1"] {
            let (open, problem) = at(gone);
            assert!(open.is_none() && problem.unwrap().ends_with("is not in this project"), "{gone}");
        }
    }

    #[test]
    fn a_map_is_read_once_and_other_text_is_not_a_map() {
        let v = MapView::new();
        let code = r#"{"steps":[{"name":"a","at":"src/main.rs:1","to":[2]},{"name":"b"}]}"#;
        let doc = v.doc(code, Some(env!("CARGO_MANIFEST_DIR"))).unwrap();
        assert!(Rc::ptr_eq(&doc, &v.doc(code, Some(env!("CARGO_MANIFEST_DIR"))).unwrap()));
        assert_eq!(doc.step_label(0), "1. a, step, src/main.rs:1");
        // A chat has no project: nothing to open, nothing wrong.
        assert!(v.doc(code, None).unwrap().files.iter().all(Option::is_none));
        assert!(v.doc("{}", None).is_none());
    }
}
