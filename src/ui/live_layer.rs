//! Lets small repeating animations play without redrawing the whole window.
//!
//! All of Mu is one GPUI view, so an animation frame requested inside it renders, lays out and
//! paints everything (6 to 8 ms). [`LiveShell`] wraps that view, caches what it drew, and draws
//! the repeating animations ([`live_anim`]) in a thin layer above it. An animation frame then only
//! wakes the shell: GPUI replays the cached window and just the animated bits are rebuilt.
//!
//! A slot takes its normal place in the layout. Only its painting moves to the layer, so:
//! - whatever is drawn over a slot must be a `deferred` element, contain a [`cover`], or call
//!   [`paint_inline`]. The last two paint slots in place again: full cost, always correct;
//! - parents that fade or slide must call [`paint_inline`] while they do.
//! - a slot must not sit inside a `deferred` element.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use gpui_kit::component::input::{InputState, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, AnyView, App, AvailableSpace, Bounds, ContentMask,
    Context, Element, ElementId, Empty, EntityId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, Pixels, Render, ScenePulse, ScenePulseWave, Size, StyleRefinement, TextStyle,
    TextStyleRefinement, Window, canvas, div, px,
};

const MAX_CONTENT: Size<AvailableSpace> = Size {
    width: AvailableSpace::MaxContent,
    height: AvailableSpace::MaxContent,
};

type Build = Rc<dyn Fn(f32) -> AnyElement>;

/// An animated element: `build` gets the animation's position (0..1) and returns the element
/// as it looks at that moment.
pub struct LiveSlot {
    id: ElementId,
    anim: Option<Animation>,
    until: Option<Instant>,
    /// Sized by its own text rather than by `size_full` inside a sized parent.
    text: bool,
    build: Build,
    in_layer: bool,
    covered: Rc<Cell<bool>>,
    /// Opacity of the elements around it, known once it is painted.
    opacity: Rc<Cell<f32>>,
}

static BENCH_LIVE_REFLOWS: AtomicU64 = AtomicU64::new(0);

/// Returns and clears the count of `live_text` slot reflows recorded during benchmarking.
pub fn take_bench_reflows() -> u64 {
    BENCH_LIVE_REFLOWS.swap(0, Ordering::Relaxed)
}

/// Wraps `child` in a zero-draw GPUI scene pulse animation (opacity and/or Y-bounce) evaluated
/// right before GPU presentation without running `Window::draw` or waking `LiveShell`.
pub fn scene_pulse(pulse: ScenePulse, child: impl IntoElement) -> AnyElement {
    ScenePulseElement {
        pulse,
        started_ago_secs: None,
        stop_after_secs: None,
        child: child.into_any_element(),
    }
    .into_any_element()
}

/// Like [`scene_pulse`], but stops automatically after `until`.
pub fn scene_pulse_until(
    pulse: ScenePulse,
    until: Option<Instant>,
    child: impl IntoElement,
) -> AnyElement {
    let stop_after_secs = until.map(|t| t.saturating_duration_since(Instant::now()).as_secs_f32());
    ScenePulseElement {
        pulse,
        started_ago_secs: None,
        stop_after_secs,
        child: child.into_any_element(),
    }
    .into_any_element()
}

/// Like [`scene_pulse`], anchored to wall-clock start time `since` and capped at `max_duration`.
pub fn scene_pulse_since(
    pulse: ScenePulse,
    since: Instant,
    max_duration: Duration,
    child: impl IntoElement,
) -> AnyElement {
    let elapsed = since.elapsed().as_secs_f32();
    let rem = (max_duration.as_secs_f32() - elapsed).max(0.0);
    ScenePulseElement {
        pulse,
        started_ago_secs: Some(elapsed),
        stop_after_secs: Some(rem),
        child: child.into_any_element(),
    }
    .into_any_element()
}

/// Smooth sine opacity pulse (`0.5 + 0.5 * sin(2π*(t+phase))`), 60 FPS cap, zero-draw.
pub fn pulse_sine(
    period_ms: u64,
    phase: f32,
    min_opacity: f32,
    max_opacity: f32,
    bounce_y_px: f32,
) -> ScenePulse {
    ScenePulse {
        period_secs: period_ms as f32 / 1000.0,
        phase,
        min_opacity,
        max_opacity,
        bounce_y_px,
        wave: ScenePulseWave::Sine,
        stop_at_secs: None,
        min_frame_interval_ms: 16,
    }
}

/// Half-sine arch opacity pulse (`sin(π*t)`), 60 FPS cap, zero-draw.
pub fn pulse_half_sine(period_ms: u64, phase: f32, min_opacity: f32, max_opacity: f32) -> ScenePulse {
    ScenePulse {
        period_secs: period_ms as f32 / 1000.0,
        phase,
        min_opacity,
        max_opacity,
        bounce_y_px: 0.0,
        wave: ScenePulseWave::HalfSine,
        stop_at_secs: None,
        min_frame_interval_ms: 16,
    }
}

/// Rectified sine opacity pulse (`|sin(2π*(t+phase))|`), 60 FPS cap, zero-draw.
pub fn pulse_abs_sine(period_ms: u64, phase: f32, min_opacity: f32, max_opacity: f32) -> ScenePulse {
    ScenePulse {
        period_secs: period_ms as f32 / 1000.0,
        phase,
        min_opacity,
        max_opacity,
        bounce_y_px: 0.0,
        wave: ScenePulseWave::AbsSine,
        stop_at_secs: None,
        min_frame_interval_ms: 16,
    }
}

/// Staggered dot-glow pulse, 60 FPS cap, zero-draw.
pub fn pulse_dot_glow(period_ms: u64, phase: f32, min_opacity: f32, max_opacity: f32) -> ScenePulse {
    ScenePulse {
        period_secs: period_ms as f32 / 1000.0,
        phase,
        min_opacity,
        max_opacity,
        bounce_y_px: 0.0,
        wave: ScenePulseWave::DotGlow,
        stop_at_secs: None,
        min_frame_interval_ms: 16,
    }
}

/// One-shot cubic ease-out fade + vertical slide starting at `start_secs` on GPUI's synced clock.
pub fn pulse_oneshot_fade_slide(
    start_secs: f32,
    duration_ms: u64,
    min_opacity: f32,
    offset_y_px: f32,
) -> ScenePulse {
    let period_secs = duration_ms as f32 / 1000.0;
    ScenePulse {
        period_secs,
        phase: start_secs,
        min_opacity,
        max_opacity: 1.0,
        bounce_y_px: offset_y_px,
        wave: ScenePulseWave::OneShotEaseOut,
        stop_at_secs: Some(start_secs + period_secs),
        min_frame_interval_ms: 8,
    }
}

/// One-shot cubic ease-out opacity transition (`from_opacity -> to_opacity`) anchored via
/// [`scene_pulse_since`].
pub fn pulse_oneshot_opacity(
    duration_ms: u64,
    from_opacity: f32,
    to_opacity: f32,
) -> ScenePulse {
    ScenePulse {
        period_secs: duration_ms as f32 / 1000.0,
        phase: 0.0,
        min_opacity: from_opacity,
        max_opacity: to_opacity,
        bounce_y_px: 0.0,
        wave: ScenePulseWave::OneShotEaseOut,
        stop_at_secs: None,
        min_frame_interval_ms: 8,
    }
}

/// Zero-draw running progress sweep + opacity pulse (`ProgressSweep`), 60 FPS cap.
pub fn pulse_progress_sweep(
    cycle_secs: f32,
    sweep_secs: f32,
    min_opacity: f32,
    max_opacity: f32,
) -> ScenePulse {
    ScenePulse {
        period_secs: cycle_secs,
        phase: 0.0,
        min_opacity,
        max_opacity,
        bounce_y_px: sweep_secs,
        wave: ScenePulseWave::ProgressSweep,
        stop_at_secs: None,
        min_frame_interval_ms: 16,
    }
}

/// Zero-draw repeating horizontal slide (`SlideX`), 60 FPS cap.
pub fn pulse_slide_x(period_ms: u64, travel_px: f32) -> ScenePulse {
    ScenePulse {
        period_secs: period_ms as f32 / 1000.0,
        phase: 0.0,
        min_opacity: 1.0,
        max_opacity: 1.0,
        bounce_y_px: travel_px,
        wave: ScenePulseWave::SlideX,
        stop_at_secs: None,
        min_frame_interval_ms: 16,
    }
}

struct ScenePulseElement {
    pulse: ScenePulse,
    started_ago_secs: Option<f32>,
    stop_after_secs: Option<f32>,
    child: AnyElement,
}

impl Element for ScenePulseElement {
    type RequestLayoutState = ();
    type PrepaintState = ();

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
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if cx.reduce_motion() {
            self.child.paint(window, cx);
            return;
        }
        let mut pulse = self.pulse;
        let synced_now = (self.started_ago_secs.is_some() || self.stop_after_secs.is_some())
            .then(|| window.synced_animation_elapsed_secs(cx));
        if let (Some(ago), Some(now)) = (self.started_ago_secs, synced_now) {
            pulse.phase = (now - ago).max(0.0);
        }
        if let (Some(rem), Some(now)) = (self.stop_after_secs, synced_now) {
            if rem <= 0.0 {
                self.child.paint(window, cx);
                return;
            }
            pulse.stop_at_secs = Some(now + rem);
        }
        window.with_scene_pulse(Some(pulse), |window| {
            self.child.paint(window, cx);
        });
    }
}

/// An animated element with a size of its own (dots, bars). `id` must be unique in the window.
#[allow(dead_code)]
pub fn live_anim(
    id: impl Into<ElementId>,
    anim: Animation,
    build: impl Fn(f32) -> AnyElement + 'static,
) -> LiveSlot {
    LiveSlot {
        id: id.into(),
        anim: Some(anim),
        until: None,
        text: false,
        build: Rc::new(build),
        in_layer: false,
        covered: Rc::default(),
        opacity: Rc::new(Cell::new(1.0)),
    }
}

/// Text that is rebuilt whenever the layer draws, e.g. a running clock. It never asks for frames
/// itself. When its size changes the whole window is laid out again around it.
pub fn live_text(
    id: impl Into<ElementId>,
    anim: Option<Animation>,
    build: impl Fn(f32) -> AnyElement + 'static,
) -> LiveSlot {
    LiveSlot {
        id: id.into(),
        anim,
        until: None,
        text: true,
        build: Rc::new(build),
        in_layer: false,
        covered: Rc::default(),
        opacity: Rc::new(Cell::new(1.0)),
    }
}

/// An element that does not move but has to stay above a slot painted before it.
pub fn above_live(id: impl Into<ElementId>, build: impl Fn() -> AnyElement + 'static) -> LiveSlot {
    LiveSlot {
        id: id.into(),
        anim: None,
        until: None,
        text: false,
        build: Rc::new(move |_| build()),
        in_layer: false,
        covered: Rc::default(),
        opacity: Rc::new(Cell::new(1.0)),
    }
}

impl LiveSlot {
    /// Stop asking for frames after `at`.
    #[allow(dead_code)]
    pub fn until(mut self, at: Option<Instant>) -> Self {
        self.until = at;
        self
    }
}

/// A slot as laid out by the last full redraw.
struct Placed {
    id: ElementId,
    owner_view: EntityId,
    anim: Option<Animation>,
    until: Option<Instant>,
    /// Natural size of the text at that redraw.
    text_size: Option<Size<Pixels>>,
    build: Build,
    bounds: Bounds<Pixels>,
    mask: ContentMask<Pixels>,
    text_style: TextStyle,
    covered: Rc<Cell<bool>>,
    opacity: Rc<Cell<f32>>,
}

#[derive(Default)]
struct Layer {
    /// The view being drawn sits inside a `LiveShell` that will draw the slots.
    hosted: bool,
    inline: bool,
    /// The coming draw was asked for by a live animation.
    tick: bool,
    /// Something changed that the cached view would not notice.
    full_redraw: bool,
    /// Whether the last frame had a screen reader active (forces full redraws).
    a11y_active: bool,
    /// Entity id of the active `LiveShell`, so clock timers can wake only the live layer.
    shell_view: Option<EntityId>,
    /// Text inputs hosted inside their own cached sub-view (`field_id -> sub_view_id`).
    isolated_text_fields: HashMap<EntityId, EntityId>,
    slots: Vec<Placed>,
    /// A covered slot with a frame rate limit has already asked for its next frame.
    capped_wake: bool,
    /// When each animation first appeared, and whether it was in the last full redraw. Shared by
    /// both ways of painting, so switching between them never restarts an animation.
    started: HashMap<ElementId, (Instant, bool)>,
}

/// Registers a text input whose updates are handled by its own cached sub-view `owner_view`,
/// so caret blinks and keystrokes dirty `owner_view` while sibling cached views replay.
pub fn register_isolated_text_field(field: EntityId, owner_view: EntityId) {
    LAYER.with_borrow_mut(|l| {
        l.isolated_text_fields.insert(field, owner_view);
    });
}

/// Returns `true` when slots are currently forced to paint inline (e.g. overlays or slides).
pub fn is_inline() -> bool {
    LAYER.with_borrow(|l| l.inline)
}

/// Clears live slots owned by `view` right before that cached sub-view re-renders.
pub fn begin_view_redraw(view: EntityId) {
    LAYER.with_borrow_mut(|l| {
        l.slots.retain(|slot| slot.owner_view != view);
    });
}

/// Keeps only live slots owned by views still mounted in this frame (plus `root_view`).
pub fn retain_mounted_views(root_view: EntityId, mounted: &[EntityId]) {
    LAYER.with_borrow_mut(|l| {
        l.slots
            .retain(|slot| slot.owner_view == root_view || mounted.contains(&slot.owner_view));
    });
}

/// Wakes only `LiveShell` (replaying the cached main window via `ScenePrefix`) to refresh live
/// clock slots without redrawing `MuApp`. Returns `true` if handled (including when no live slots
/// are mounted and nothing needs to draw).
pub fn tick_live_layer(cx: &mut App) -> bool {
    let target = LAYER.with_borrow(|l| {
        if l.a11y_active {
            return None;
        }
        let shell = l.shell_view?;
        Some((shell, !l.slots.is_empty()))
    });
    match target {
        Some((shell, has_slots)) => {
            if has_slots {
                cx.notify(shell);
            }
            true
        }
        None => false,
    }
}

thread_local! {
    // ponytail: one layer per UI thread, enough for Mu's single window; key by window id if a
    // second window ever hosts a LiveShell.
    static LAYER: RefCell<Layer> = RefCell::default();
}

/// Call at the start of the wrapped root view's `render`. Clears only slots owned directly by
/// `root_view`; slots owned by clean nested cached sub-views remain alive until those sub-views
/// redraw or unmount (pruned via [`retain_mounted_views`]).
pub fn begin_root_redraw(root_view: EntityId) {
    LAYER.with_borrow_mut(|l| {
        l.slots.retain(|slot| slot.owner_view != root_view);
        l.inline = false;
        if l.slots.is_empty() {
            l.started.retain(|_, (_, seen)| std::mem::take(seen));
        }
    });
}

/// Call at the start of the wrapped view's `render` when no nested cached sub-views are used.
#[allow(dead_code)]
pub fn begin_full_redraw() {
    LAYER.with_borrow_mut(|l| {
        l.slots.clear();
        l.inline = false;
        l.started.retain(|_, (_, seen)| std::mem::take(seen));
    });
}

/// Paints this redraw's slots in place, inside the wrapped view.
pub fn paint_inline() {
    LAYER.with_borrow_mut(|l| l.inline = true);
}

/// Put inside an element that is drawn over earlier ones: slots below it are painted in place.
pub fn cover() -> impl IntoElement {
    canvas(
        |bounds, _, _| {
            LAYER.with_borrow_mut(|l| {
                l.slots.retain(|slot| {
                    let hit = slot.bounds.intersects(&bounds);
                    if hit {
                        slot.covered.set(true);
                    }
                    !hit
                })
            })
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

fn phase(id: &ElementId, anim: Option<&Animation>, cx: &App) -> f32 {
    let Some(anim) = anim.filter(|a| !a.duration.is_zero() && !cx.reduce_motion()) else {
        return 0.0;
    };
    let start = LAYER.with_borrow_mut(|l| {
        let entry = l.started.entry(id.clone()).or_insert_with(|| (Instant::now(), true));
        entry.1 = true;
        entry.0
    });
    (anim.easing)((start.elapsed().as_secs_f64() / anim.duration.as_secs_f64()).fract() as f32)
}

/// The element for this moment, asking for the next frame if it is still moving.
fn moving(id: &ElementId, anim: &Option<Animation>, until: Option<Instant>, build: &Build, cx: &App) -> AnyElement {
    let now = phase(id, anim.as_ref(), cx);
    match anim {
        Some(anim) if until.is_none_or(|t| Instant::now() < t) => {
            let build = build.clone();
            Empty
                .into_any_element()
                .with_animation(id.clone(), anim.clone(), move |_, _| build(now))
                .into_any_element()
        }
        _ => build(now),
    }
}

impl Element for LiveSlot {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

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
    ) -> (LayoutId, AnyElement) {
        self.in_layer = LAYER.with_borrow(|l| l.hosted && !l.inline);
        let mut child = if self.in_layer {
            (self.build)(phase(&self.id, self.anim.as_ref(), cx))
        } else {
            moving(&self.id, &self.anim, self.until, &self.build, cx)
        };
        (child.request_layout(window, cx), child)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        child: &mut AnyElement,
        window: &mut Window,
        cx: &mut App,
    ) {
        child.prepaint(window, cx);
        if !self.in_layer {
            return;
        }
        let text_size = self.text.then(|| {
            (self.build)(phase(&self.id, self.anim.as_ref(), cx)).layout_as_root(
                MAX_CONTENT,
                window,
                cx,
            )
        });
        let placed = Placed {
            id: self.id.clone(),
            owner_view: window.current_view(),
            anim: self.anim.clone(),
            until: self.until,
            text_size,
            build: self.build.clone(),
            bounds,
            mask: window.content_mask(),
            text_style: window.text_style(),
            covered: self.covered.clone(),
            opacity: self.opacity.clone(),
        };
        LAYER.with_borrow_mut(|l| l.slots.push(placed));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        child: &mut AnyElement,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.in_layer && !self.covered.get() {
            self.opacity.set(window.element_opacity());
            return;
        }
        child.paint(window, cx);
        let Some(anim) = self.anim.as_ref().filter(|_| self.in_layer) else {
            return;
        };
        if self.until.is_some_and(|t| Instant::now() >= t) || cx.reduce_motion() {
            return;
        }
        let Some(max_fps) = anim.max_fps.filter(|fps| fps.is_finite() && *fps > 0.0) else {
            window.request_animation_frame();
            return;
        };
        if LAYER.with_borrow_mut(|l| std::mem::replace(&mut l.capped_wake, true)) {
            return;
        }
        let view = window.current_view();
        cx.spawn(async move |cx| {
            cx.background_executor().timer(Duration::from_secs_f32(1.0 / max_fps)).await;
            LAYER.with_borrow_mut(|l| l.capped_wake = false);
            cx.update(|cx| cx.notify(view));
        })
        .detach();
    }
}

fn refinement(s: TextStyle) -> TextStyleRefinement {
    TextStyleRefinement {
        color: Some(s.color),
        font_family: Some(s.font_family),
        font_features: Some(s.font_features),
        font_fallbacks: s.font_fallbacks,
        font_size: Some(s.font_size),
        line_height: Some(s.line_height),
        font_weight: Some(s.font_weight),
        font_style: Some(s.font_style),
        background_color: s.background_color,
        underline: s.underline,
        strikethrough: s.strikethrough,
        white_space: Some(s.white_space),
        text_overflow: s.text_overflow,
        text_align: Some(s.text_align),
        line_clamp: s.line_clamp,
    }
}

/// Draws the slots above the wrapped view.
fn live_layer(view: EntityId) -> impl IntoElement {
    canvas(
        move |_, window, cx| {
            let slots = LAYER.with_borrow_mut(|l| std::mem::take(&mut l.slots));
            let mut drawn = Vec::with_capacity(slots.len());
            for slot in &slots {
                if !slot.bounds.intersects(&slot.mask.bounds) {
                    continue;
                }
                let mask = Some(slot.mask.clone());
                let style = Some(refinement(slot.text_style.clone()));
                let mut el = moving(&slot.id, &slot.anim, slot.until, &slot.build, cx);
                window.with_content_mask(mask.clone(), |window| {
                    window.with_text_style(style.clone(), |window| {
                        let natural = slot.text_size.map(|was| {
                            let now = el.layout_as_root(MAX_CONTENT, window, cx);
                            // Only reflow the cached main window if the updated clock actually
                            // overflows its reserved slot box or changes line height. Minor
                            // proportional-digit jitter (`1.1s` vs `1.2s`) must never bust cache.
                            if now.width > slot.bounds.size.width + px(1.0)
                                || (now.height - was.height).abs() > px(1.0)
                            {
                                if gpui_kit::is_frame_bench_enabled() {
                                    BENCH_LIVE_REFLOWS.fetch_add(1, Ordering::Relaxed);
                                }
                                window.on_next_frame(move |_, cx| cx.notify(view));
                            }
                            was
                        });
                        // Text keeps its natural width unless its place in the layout squeezed it.
                        if natural.is_none_or(|n| n.width > slot.bounds.size.width + px(1.)) {
                            el.layout_as_root(slot.bounds.size.into(), window, cx);
                        }
                        el.prepaint_at(slot.bounds.origin, window, cx);
                    })
                });
                drawn.push((el, mask, style, slot.opacity.clone()));
            }
            LAYER.with_borrow_mut(|l| {
                l.slots = slots;
                l.hosted = false;
            });
            drawn
        },
        |_, drawn, window, cx| {
            for (mut el, mask, style, opacity) in drawn {
                window.with_content_mask(mask, |window| {
                    window.with_text_style(style, |window| {
                        window.with_element_opacity(Some(opacity.get()), |window| el.paint(window, cx))
                    })
                });
            }
        },
    )
    .absolute()
    .inset_0()
}

/// Wraps the app's main view: caches it and draws the live layer on top.
pub struct LiveShell {
    view: AnyView,
    flip: bool,
}

impl LiveShell {
    /// Makes text fields report their changes to the shell. Call before the wrapped view is
    /// created: they are not views, so GPUI does not mark a cached view that shows them as changed.
    pub fn watch_text_fields(cx: &mut App) {
        fn on_field_change(field_id: EntityId, cx: &mut App) {
            let isolated = LAYER.with_borrow_mut(|l| {
                l.full_redraw = true;
                l.isolated_text_fields.get(&field_id).copied()
            });
            if let Some(owner_view) = isolated {
                cx.notify(owner_view);
            }
        }
        cx.observe_new::<InputState>(|_, _, cx| {
            let id = cx.entity_id();
            cx.observe_self(move |_, cx| on_field_change(id, cx)).detach();
        })
        .detach();
        cx.observe_new::<TextareaState>(|_, _, cx| {
            let id = cx.entity_id();
            cx.observe_self(move |_, cx| on_field_change(id, cx)).detach();
        })
        .detach();
    }

    pub fn new(view: impl Into<AnyView>, cx: &mut Context<Self>) -> Self {
        let shell_id = cx.entity_id();
        LAYER.with_borrow_mut(|l| l.shell_view = Some(shell_id));
        cx.observe_self(|_, _| LAYER.with_borrow_mut(|l| l.tick = true)).detach();
        Self { view: view.into(), flip: false }
    }
}

impl Render for LiveShell {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        // A replayed view is missing from the accessibility tree, so screen readers get full redraws.
        let a11y = window.is_a11y_active();
        let replay = LAYER.with_borrow_mut(|l| {
            l.hosted = true;
            l.a11y_active = a11y;
            let full = std::mem::take(&mut l.full_redraw);
            std::mem::take(&mut l.tick) && !full && !a11y
        });
        // Replay only when a live animation alone asked for this frame. Otherwise change the
        // inherited text color, which is part of GPUI's cache key and is never visible: the
        // wrapped view sets its own.
        if !replay {
            self.flip = !self.flip;
        }
        div()
            .size_full()
            .text_color(if self.flip { gpui_kit::black() } else { gpui_kit::white() })
            .child(self.view.clone().cached(StyleRefinement::default().size_full()))
            .child(live_layer(self.view.entity_id()))
    }
}
