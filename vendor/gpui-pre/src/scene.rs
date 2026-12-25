// Modified for mu: what changed is listed above `[patch.crates-io]` in the root Cargo.toml.
// todo("windows"): remove
#![cfg_attr(windows, allow(dead_code))]

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{
    AtlasTextureId, AtlasTile, Background, Bounds, ContentMask, Corners, Edges, HitboxId, Hsla,
    NativeViewId, Path, PathTiles, Pixels, Point, Radians, ScaledPixels, Size, TimedTransformation,
    bounds_tree::BoundsTree,
};
use smallvec::SmallVec;
use std::{
    collections::VecDeque, fmt::Debug, iter::Peekable, ops::Range, rc::Rc, slice, time::Duration,
};

#[expect(missing_docs)]
pub type DrawOrder = u32;

/// A boolean stored as a `u32` so that GPU-facing structs contain no
/// compiler-inserted padding bytes, which would be undefined behavior to
/// reinterpret as `&[u8]` when writing instance buffers. Guaranteed to be
/// `0` or `1` by construction; shaders read it as a `u32`/`uint`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
#[repr(transparent)]
pub struct PaddedBool32(u32);

impl From<bool> for PaddedBool32 {
    fn from(value: bool) -> Self {
        PaddedBool32(value as u32)
    }
}

impl PaddedBool32 {
    /// The wrapped boolean.
    pub fn as_bool(self) -> bool {
        self.0 != 0
    }
}

struct Layer {
    primitives: SmallVec<[Range<usize>; 1]>,
    bounds: Bounds<ScaledPixels>,
    max_kind: PrimitiveKind,
    max_shared_kind: PrimitiveKind,
    /// Whether a native view was painted in the layer, which then can't be
    /// drawn as one: what was painted after the view has to cover it.
    has_native_view: bool,
}

/// Wave shape for a zero-draw [`ScenePulse`] animation evaluated directly on scene primitives.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ScenePulseWave {
    /// Smooth sine in `[0, 1]`: `0.5 + 0.5 * sin(2π * (t + phase))`.
    Sine,
    /// Half-sine arch in `[0, 1]`: `sin(π * (t + phase).fract())`.
    HalfSine,
    /// Rectified sine in `[0, 1]`: `|sin(2π * (t + phase))|`.
    AbsSine,
    /// Raised-cosine glow for staggered loading dots.
    DotGlow,
    /// Cosine starting at peak `1.0`: `0.5 + 0.5 * cos(2π * (t + phase))`.
    Cosine,
    /// One-shot cubic ease-out `1 - (1 - t)^3` from `phase` (start secs) over `period_secs`.
    OneShotEaseOut,
    /// Running progress bar sweep (`dt % period_secs` clamped over `bounce_y_px` sweep secs)
    /// with pulsing opacity (`min_opacity..=max_opacity`), clipping quad content mask width.
    ProgressSweep,
    /// Horizontal repeating linear slide (`origin.x += bounce_y_px * cycle`) over `period_secs`.
    SlideX,
}

/// Zero-draw opacity and/or vertical-offset animation evaluated directly on cached scene
/// primitives right before GPU presentation, bypassing `Window::draw`.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ScenePulse {
    /// Cycle duration (or one-shot duration) in seconds.
    pub period_secs: f32,
    /// Phase offset in `[0.0, 1.0)` for repeating waves, or start time (seconds on GPUI's
    /// synced animation clock) for [`ScenePulseWave::OneShotEaseOut`].
    pub phase: f32,
    /// Opacity multiplier at wave minimum (`0.0..=1.0`).
    pub min_opacity: f32,
    /// Opacity multiplier at wave maximum (`0.0..=1.0`).
    pub max_opacity: f32,
    /// Vertical offset in logical pixels at wave peak (for repeating waves) or at `t = 0`
    /// (for [`ScenePulseWave::OneShotEaseOut`], easing smoothly to `0.0`).
    pub bounce_y_px: f32,
    /// Wave shape.
    pub wave: ScenePulseWave,
    /// Optional stop time (seconds on GPUI's synced animation clock).
    pub stop_at_secs: Option<f32>,
    /// Minimum present interval in milliseconds while only animations drive frames
    /// (`0` = display sync; `16` = 60 FPS cap).
    pub min_frame_interval_ms: u16,
}

impl ScenePulse {
    /// Evaluates `(opacity_factor, offset_y_px)` at `elapsed_secs` on the synced animation clock.
    #[inline]
    pub fn eval(&self, elapsed_secs: f32) -> (f32, f32) {
        if self.period_secs <= 0.0 {
            return (self.max_opacity, 0.0);
        }
        if let Some(stop) = self.stop_at_secs
            && elapsed_secs >= stop
        {
            return match self.wave {
                ScenePulseWave::OneShotEaseOut => (self.max_opacity, 0.0),
                _ => (self.max_opacity, 0.0),
            };
        }
        match self.wave {
            ScenePulseWave::OneShotEaseOut => {
                let raw = ((elapsed_secs - self.phase) / self.period_secs).clamp(0.0, 1.0);
                let inv = 1.0 - raw;
                let eased = 1.0 - inv * inv * inv;
                let alpha = self.min_opacity + (self.max_opacity - self.min_opacity) * eased;
                let dy = self.bounce_y_px * (1.0 - eased);
                (alpha, dy)
            }
            ScenePulseWave::ProgressSweep | ScenePulseWave::SlideX => (self.max_opacity, 0.0),
            _ => {
                let cycle = (elapsed_secs / self.period_secs + self.phase).rem_euclid(1.0);
                let w = match self.wave {
                    ScenePulseWave::Sine => {
                        ((cycle * std::f32::consts::TAU).sin() * 0.5 + 0.5).clamp(0.0, 1.0)
                    }
                    ScenePulseWave::HalfSine => {
                        (cycle * std::f32::consts::PI).sin().clamp(0.0, 1.0)
                    }
                    ScenePulseWave::AbsSine => {
                        (cycle * std::f32::consts::TAU).sin().abs().clamp(0.0, 1.0)
                    }
                    ScenePulseWave::DotGlow => {
                        let c = 0.5 - 0.5 * (cycle * std::f32::consts::TAU).cos();
                        (c * c).clamp(0.0, 1.0)
                    }
                    ScenePulseWave::Cosine => {
                        (0.5 + 0.5 * (cycle * std::f32::consts::TAU).cos()).clamp(0.0, 1.0)
                    }
                    ScenePulseWave::OneShotEaseOut
                    | ScenePulseWave::ProgressSweep
                    | ScenePulseWave::SlideX => unreachable!(),
                };
                let alpha = self.min_opacity + (self.max_opacity - self.min_opacity) * w;
                let dy = self.bounce_y_px * w;
                (alpha, dy)
            }
        }
    }

    /// Evaluates `(opacity, fill_fraction)` for [`ScenePulseWave::ProgressSweep`].
    #[inline]
    pub fn eval_progress(&self, elapsed_secs: f32) -> (f32, f32) {
        let mut dt = (elapsed_secs - self.phase).max(0.0);
        if let Some(stop) = self.stop_at_secs {
            let max_dt = (stop - self.phase).max(0.0);
            dt = dt.min(max_dt);
        }
        let wave = 0.5 + 0.5 * (dt * 4.8).sin();
        let alpha = (self.min_opacity + (self.max_opacity - self.min_opacity) * wave).clamp(0.0, 1.0);
        let cycle = self.period_secs.max(1e-4);
        let sweep = if self.bounce_y_px > 0.0 {
            self.bounce_y_px
        } else {
            cycle
        };
        let phase = dt % cycle;
        let progress = if phase >= sweep {
            1.0
        } else {
            (phase / sweep).clamp(0.0, 1.0)
        };
        (alpha, progress)
    }

    /// Evaluates `(opacity, dx_px)` for [`ScenePulseWave::SlideX`].
    #[inline]
    pub fn eval_slide_x(&self, elapsed_secs: f32) -> (f32, f32) {
        if self.period_secs <= 0.0 {
            return (self.max_opacity, 0.0);
        }
        let cycle = (elapsed_secs / self.period_secs + self.phase).rem_euclid(1.0);
        (self.max_opacity, self.bounce_y_px * cycle)
    }

    /// True once a finite animation (`OneShotEaseOut` or `stop_at_secs`) has settled.
    #[inline]
    pub fn is_finished(&self, elapsed_secs: f32) -> bool {
        if let Some(stop) = self.stop_at_secs
            && elapsed_secs >= stop
        {
            return true;
        }
        matches!(self.wave, ScenePulseWave::OneShotEaseOut)
            && elapsed_secs >= self.phase + self.period_secs
    }

    #[inline]
    fn frame_interval(&self) -> Duration {
        if self.min_frame_interval_ms == 0 {
            Duration::ZERO
        } else {
            Duration::from_millis(self.min_frame_interval_ms as u64)
        }
    }
}

#[derive(Copy, Clone, Debug)]
struct QuadPulse {
    pulse: ScenePulse,
    scale_factor: f32,
    base_bg: Background,
    base_border: Hsla,
    base_origin_x: ScaledPixels,
    base_origin_y: ScaledPixels,
    base_width: ScaledPixels,
    base_mask_left: ScaledPixels,
    base_mask_right: ScaledPixels,
    index: usize,
}

#[derive(Copy, Clone, Debug)]
struct SpritePulse {
    pulse: ScenePulse,
    scale_factor: f32,
    base_color: Hsla,
    base_origin_y: ScaledPixels,
    index: usize,
}

#[derive(Copy, Clone, Debug)]
struct ShadowPulse {
    pulse: ScenePulse,
    scale_factor: f32,
    base_color: Hsla,
    base_origin_y: ScaledPixels,
    base_shape_origin_y: ScaledPixels,
    index: usize,
}

#[derive(Copy, Clone, Debug)]
struct UnderlinePulse {
    pulse: ScenePulse,
    scale_factor: f32,
    base_color: Hsla,
    base_origin_y: ScaledPixels,
    index: usize,
}

#[derive(Copy, Clone, Debug)]
struct PolychromePulse {
    pulse: ScenePulse,
    scale_factor: f32,
    base_opacity: f32,
    base_origin_y: ScaledPixels,
    index: usize,
}

#[derive(Copy, Clone, Default, PartialEq, Eq)]
struct PrimitiveCounts {
    shadows: usize,
    quads: usize,
    paths: usize,
    underlines: usize,
    monochrome_sprites: usize,
    subpixel_sprites: usize,
    polychrome_sprites: usize,
    surfaces: usize,
    native_views: usize,
    animations: usize,
    quad_pulses: usize,
    mono_pulses: usize,
    subpixel_pulses: usize,
    shadow_pulses: usize,
    underline_pulses: usize,
    polychrome_pulses: usize,
}

/// Opaque mark captured before painting a cached view so its painted primitives can be sealed
/// into an O(N) memcpy-replayable pre-sorted [`SceneChunk`].
#[derive(Copy, Clone)]
pub(crate) struct SceneChunkMark {
    op_start: usize,
    counts: PrimitiveCounts,
    order_base: DrawOrder,
}

#[derive(Clone)]
struct SceneChunkEntry {
    op_range: Range<usize>,
    chunk: Rc<SceneChunk>,
}

#[derive(Clone)]
enum OpSegment {
    Raw {
        op_range: Range<usize>,
        raw_start: usize,
    },
    Chunk {
        op_range: Range<usize>,
        chunk: Rc<SceneChunk>,
    },
}

impl OpSegment {
    #[inline]
    fn op_range(&self) -> Range<usize> {
        match self {
            OpSegment::Raw { op_range, .. } | OpSegment::Chunk { op_range, .. } => op_range.clone(),
        }
    }
}

/// Immutable pre-sorted snapshot of any cached view's scene range so replaying it at any offset
/// copies already-ordered primitives via memcpy + constant order shift without R-tree construction
/// or re-sorting.
struct SceneChunk {
    op_len: usize,
    order_span: DrawOrder,
    raw_ops: Vec<PaintOperation>,
    op_segments: SmallVec<[OpSegment; 8]>,
    sub_chunks: SmallVec<[SceneChunkEntry; 8]>,
    shadows: Vec<Shadow>,
    quads: Vec<Quad>,
    paths: Vec<PaintedPath>,
    underlines: Vec<Underline>,
    monochrome_sprites: Vec<MonochromeSprite>,
    subpixel_sprites: Vec<SubpixelSprite>,
    polychrome_sprites: Vec<PolychromeSprite>,
    surfaces: Vec<PaintSurface>,
    quad_pulses: Vec<QuadPulse>,
    mono_pulses: Vec<SpritePulse>,
    subpixel_pulses: Vec<SpritePulse>,
    shadow_pulses: Vec<ShadowPulse>,
    underline_pulses: Vec<UnderlinePulse>,
    polychrome_pulses: Vec<PolychromePulse>,
}

#[derive(Default)]
#[expect(missing_docs)]
pub struct Scene {
    pub(crate) paint_operations: Vec<PaintOperation>,
    op_segments: SmallVec<[OpSegment; 16]>,
    total_op_len: usize,
    chunks: SmallVec<[SceneChunkEntry; 16]>,
    sorted_counts: PrimitiveCounts,
    order_offset: DrawOrder,
    primitive_bounds: BoundsTree<ScaledPixels>,
    layer_stack: Vec<usize>,
    layers: VecDeque<Layer>,
    pulse_stack: SmallVec<[(ScenePulse, f32); 4]>,
    pub shadows: Vec<Shadow>,
    pub quads: Vec<Quad>,
    pub paths: Vec<PaintedPath>,
    pub underlines: Vec<Underline>,
    pub monochrome_sprites: Vec<MonochromeSprite>,
    pub subpixel_sprites: Vec<SubpixelSprite>,
    pub polychrome_sprites: Vec<PolychromeSprite>,
    pub surfaces: Vec<PaintSurface>,
    pub native_views: Vec<PaintNativeView>,
    animations: Vec<SpriteAnimation>,
    quad_pulses: Vec<QuadPulse>,
    mono_pulses: Vec<SpritePulse>,
    subpixel_pulses: Vec<SpritePulse>,
    shadow_pulses: Vec<ShadowPulse>,
    underline_pulses: Vec<UnderlinePulse>,
    polychrome_pulses: Vec<PolychromePulse>,
}

#[expect(missing_docs)]
impl Scene {
    pub fn clear(&mut self) {
        self.paint_operations.clear();
        self.op_segments.clear();
        self.total_op_len = 0;
        self.chunks.clear();
        self.sorted_counts = PrimitiveCounts::default();
        self.order_offset = 0;
        self.primitive_bounds.clear();
        self.layer_stack.clear();
        self.layers.clear();
        self.pulse_stack.clear();
        self.paths.clear();
        self.shadows.clear();
        self.quads.clear();
        self.underlines.clear();
        self.monochrome_sprites.clear();
        self.subpixel_sprites.clear();
        self.polychrome_sprites.clear();
        self.surfaces.clear();
        self.native_views.clear();
        self.animations.clear();
        self.quad_pulses.clear();
        self.mono_pulses.clear();
        self.subpixel_pulses.clear();
        self.shadow_pulses.clear();
        self.underline_pulses.clear();
        self.polychrome_pulses.clear();
    }

    #[inline]
    fn counts(&self) -> PrimitiveCounts {
        PrimitiveCounts {
            shadows: self.shadows.len(),
            quads: self.quads.len(),
            paths: self.paths.len(),
            underlines: self.underlines.len(),
            monochrome_sprites: self.monochrome_sprites.len(),
            subpixel_sprites: self.subpixel_sprites.len(),
            polychrome_sprites: self.polychrome_sprites.len(),
            surfaces: self.surfaces.len(),
            native_views: self.native_views.len(),
            animations: self.animations.len(),
            quad_pulses: self.quad_pulses.len(),
            mono_pulses: self.mono_pulses.len(),
            subpixel_pulses: self.subpixel_pulses.len(),
            shadow_pulses: self.shadow_pulses.len(),
            underline_pulses: self.underline_pulses.len(),
            polychrome_pulses: self.polychrome_pulses.len(),
        }
    }

    #[inline]
    fn push_raw_op(&mut self, op: PaintOperation) {
        let raw_idx = self.paint_operations.len();
        self.paint_operations.push(op);
        let op_pos = self.total_op_len;
        self.total_op_len += 1;
        match self.op_segments.last_mut() {
            Some(OpSegment::Raw { op_range, .. }) if op_range.end == op_pos => {
                op_range.end += 1;
            }
            _ => {
                self.op_segments.push(OpSegment::Raw {
                    op_range: op_pos..(op_pos + 1),
                    raw_start: raw_idx,
                });
            }
        }
    }

    pub(crate) fn push_pulse(&mut self, pulse: ScenePulse, scale_factor: f32) {
        self.pulse_stack.push((pulse, scale_factor));
        self.push_raw_op(PaintOperation::PushPulse(pulse, scale_factor));
    }

    pub(crate) fn is_pulsing(&self) -> bool {
        !self.pulse_stack.is_empty()
    }

    pub(crate) fn pop_pulse(&mut self) {
        self.pulse_stack.pop();
        self.push_raw_op(PaintOperation::PopPulse);
    }

    /// Sorts any unsealed primitives since `self.sorted_counts` and advances `order_offset` so
    /// subsequent primitives or replayed chunks receive strictly higher draw orders.
    fn flush_unsealed_barrier(&mut self) {
        let tree_max = self.primitive_bounds.max_order();
        if tree_max > 0 {
            let base = self.sorted_counts;
            self.sort_primitives_from(base);
            self.order_offset += tree_max;
            self.primitive_bounds.clear();
            self.sorted_counts = self.counts();
        }
    }

    /// Captures a chunk start boundary before painting a cached view.
    pub(crate) fn begin_chunk(&mut self) -> Option<SceneChunkMark> {
        if !self.layer_stack.is_empty() || !self.pulse_stack.is_empty() {
            return None;
        }
        self.flush_unsealed_barrier();
        Some(SceneChunkMark {
            op_start: self.total_op_len,
            counts: self.counts(),
            order_base: self.order_offset,
        })
    }

    /// Seals everything painted since `mark` into an immutable pre-sorted [`SceneChunk`] so future
    /// cached replays of this view copy primitives directly without R-tree construction or sorting.
    pub(crate) fn seal_chunk(&mut self, mark: SceneChunkMark) {
        if !self.layer_stack.is_empty()
            || !self.pulse_stack.is_empty()
            || self.native_views.len() != mark.counts.native_views
            || self.animations.len() != mark.counts.animations
        {
            return;
        }
        let op_end = self.total_op_len;
        let op_len = op_end.saturating_sub(mark.op_start);
        if op_len < 12 {
            return;
        }
        self.flush_unsealed_barrier();
        let order_base = mark.order_base;
        let order_span = self.order_offset.saturating_sub(order_base);
        let c = mark.counts;

        let mut shadows = self.shadows[c.shadows..].to_vec();
        let mut quads = self.quads[c.quads..].to_vec();
        let mut paths = self.paths[c.paths..].to_vec();
        let mut underlines = self.underlines[c.underlines..].to_vec();
        let mut monochrome_sprites = self.monochrome_sprites[c.monochrome_sprites..].to_vec();
        let mut subpixel_sprites = self.subpixel_sprites[c.subpixel_sprites..].to_vec();
        let mut polychrome_sprites = self.polychrome_sprites[c.polychrome_sprites..].to_vec();
        let mut surfaces = self.surfaces[c.surfaces..].to_vec();
        if order_base != 0 {
            for s in &mut shadows {
                s.order -= order_base;
            }
            for q in &mut quads {
                q.order -= order_base;
            }
            for p in &mut paths {
                p.order -= order_base;
            }
            for u in &mut underlines {
                u.order -= order_base;
            }
            for s in &mut monochrome_sprites {
                s.order -= order_base;
            }
            for s in &mut subpixel_sprites {
                s.order -= order_base;
            }
            for s in &mut polychrome_sprites {
                s.order -= order_base;
            }
            for s in &mut surfaces {
                s.order -= order_base;
            }
        }

        let mut quad_pulses = self.quad_pulses[c.quad_pulses..].to_vec();
        let mut mono_pulses = self.mono_pulses[c.mono_pulses..].to_vec();
        let mut subpixel_pulses = self.subpixel_pulses[c.subpixel_pulses..].to_vec();
        let mut shadow_pulses = self.shadow_pulses[c.shadow_pulses..].to_vec();
        let mut underline_pulses = self.underline_pulses[c.underline_pulses..].to_vec();
        let mut polychrome_pulses = self.polychrome_pulses[c.polychrome_pulses..].to_vec();
        if c.quads != 0 {
            for p in &mut quad_pulses {
                p.index -= c.quads;
            }
        }
        if c.monochrome_sprites != 0 {
            for p in &mut mono_pulses {
                p.index -= c.monochrome_sprites;
            }
        }
        if c.subpixel_sprites != 0 {
            for p in &mut subpixel_pulses {
                p.index -= c.subpixel_sprites;
            }
        }
        if c.shadows != 0 {
            for p in &mut shadow_pulses {
                p.index -= c.shadows;
            }
        }
        if c.underlines != 0 {
            for p in &mut underline_pulses {
                p.index -= c.underlines;
            }
        }
        if c.polychrome_sprites != 0 {
            for p in &mut polychrome_pulses {
                p.index -= c.polychrome_sprites;
            }
        }

        let mut sub_chunks = SmallVec::new();
        for entry in &self.chunks {
            if entry.op_range.start >= mark.op_start && entry.op_range.end <= op_end {
                sub_chunks.push(SceneChunkEntry {
                    op_range: (entry.op_range.start - mark.op_start)
                        ..(entry.op_range.end - mark.op_start),
                    chunk: Rc::clone(&entry.chunk),
                });
            }
        }

        let mut raw_ops = Vec::new();
        let mut op_segments = SmallVec::new();
        for seg in &self.op_segments {
            let r = seg.op_range();
            if r.end <= mark.op_start || r.start >= op_end {
                continue;
            }
            match seg {
                OpSegment::Raw {
                    op_range,
                    raw_start,
                } => {
                    let s = op_range.start.max(mark.op_start);
                    let e = op_range.end.min(op_end);
                    let src_start = raw_start + (s - op_range.start);
                    let dst_raw_start = raw_ops.len();
                    raw_ops.extend(
                        self.paint_operations[src_start..(src_start + (e - s))]
                            .iter()
                            .cloned(),
                    );
                    op_segments.push(OpSegment::Raw {
                        op_range: (s - mark.op_start)..(e - mark.op_start),
                        raw_start: dst_raw_start,
                    });
                }
                OpSegment::Chunk { op_range, chunk } => {
                    if op_range.start >= mark.op_start && op_range.end <= op_end {
                        op_segments.push(OpSegment::Chunk {
                            op_range: (op_range.start - mark.op_start)
                                ..(op_range.end - mark.op_start),
                            chunk: Rc::clone(chunk),
                        });
                    }
                }
            }
        }

        let chunk = Rc::new(SceneChunk {
            op_len,
            order_span,
            raw_ops,
            op_segments,
            sub_chunks,
            shadows,
            quads,
            paths,
            underlines,
            monochrome_sprites,
            subpixel_sprites,
            polychrome_sprites,
            surfaces,
            quad_pulses,
            mono_pulses,
            subpixel_pulses,
            shadow_pulses,
            underline_pulses,
            polychrome_pulses,
        });
        self.chunks.push(SceneChunkEntry {
            op_range: mark.op_start..op_end,
            chunk,
        });
    }

    /// Inserts a sprite that [`Self::advance_animations`] keeps moving. The
    /// sprite's color is taken as its color before the animation's alpha.
    pub(crate) fn insert_animated_sprite(
        &mut self,
        mut sprite: MonochromeSprite,
        mut animation: SpriteAnimation,
    ) {
        sprite.animation = SpriteAnimationId(self.animations.len() as u32);
        animation.base_color = sprite.color;
        if self.try_insert_primitive(sprite.into()) {
            self.animations.push(animation);
        }
    }

    /// How long the window may wait between presents of this scene while only
    /// its animations need a frame: `None` when nothing in it animates, and
    /// zero when an animation wants every frame.
    pub(crate) fn animation_frame_interval(&self, elapsed: Duration) -> Option<Duration> {
        let mut interval = self
            .animations
            .iter()
            .map(|animation| {
                animation
                    .transformation
                    .min_frame_interval()
                    .unwrap_or_default()
            })
            .min();
        let elapsed_secs = elapsed.as_secs_f32();
        let mut consider = |pulse: &ScenePulse| {
            if !pulse.is_finished(elapsed_secs) {
                let d = pulse.frame_interval();
                interval = Some(interval.map_or(d, |cur| cur.min(d)));
            }
        };
        for p in &self.quad_pulses {
            consider(&p.pulse);
        }
        for p in &self.mono_pulses {
            consider(&p.pulse);
        }
        for p in &self.subpixel_pulses {
            consider(&p.pulse);
        }
        for p in &self.shadow_pulses {
            consider(&p.pulse);
        }
        for p in &self.underline_pulses {
            consider(&p.pulse);
        }
        for p in &self.polychrome_pulses {
            consider(&p.pulse);
        }
        interval
    }

    /// Moves every animated sprite and pulsing primitive to its pose at `elapsed` time on
    /// the app's synced animation clock, without the scene being rebuilt.
    pub(crate) fn advance_animations(&mut self, elapsed: Duration) {
        for animation in &self.animations {
            let Some(sprite) = self.monochrome_sprites.get_mut(animation.sprite_index) else {
                continue;
            };
            let pose = animation.transformation.at(elapsed);
            sprite.transformation = pose.into_matrix(animation.center, animation.scale_factor);
            sprite.color = animation.base_color.opacity(pose.alpha_factor());
        }
        let elapsed_secs = elapsed.as_secs_f32();
        for p in &self.quad_pulses {
            if let Some(quad) = self.quads.get_mut(p.index) {
                match p.pulse.wave {
                    ScenePulseWave::ProgressSweep => {
                        let (alpha, progress) = p.pulse.eval_progress(elapsed_secs);
                        quad.background = p.base_bg.opacity(alpha);
                        quad.border_color = p.base_border.opacity(alpha);
                        let sweep_right =
                            ScaledPixels(p.base_origin_x.0 + p.base_width.0 * progress);
                        let clipped_right = sweep_right
                            .min(p.base_mask_right)
                            .max(p.base_mask_left);
                        quad.content_mask.bounds.size.width =
                            ScaledPixels((clipped_right.0 - p.base_mask_left.0).max(0.0));
                    }
                    ScenePulseWave::SlideX => {
                        let (alpha, dx) = p.pulse.eval_slide_x(elapsed_secs);
                        quad.background = p.base_bg.opacity(alpha);
                        quad.border_color = p.base_border.opacity(alpha);
                        quad.bounds.origin.x =
                            ScaledPixels(p.base_origin_x.0 + dx * p.scale_factor);
                    }
                    _ => {
                        let (alpha, dy) = p.pulse.eval(elapsed_secs);
                        quad.background = p.base_bg.opacity(alpha);
                        quad.border_color = p.base_border.opacity(alpha);
                        if p.pulse.bounce_y_px != 0.0 {
                            quad.bounds.origin.y =
                                ScaledPixels(p.base_origin_y.0 + dy * p.scale_factor);
                        }
                    }
                }
            }
        }
        for p in &self.mono_pulses {
            if let Some(sprite) = self.monochrome_sprites.get_mut(p.index) {
                let (alpha, dy) = p.pulse.eval(elapsed_secs);
                sprite.color = p.base_color.opacity(alpha);
                if p.pulse.bounce_y_px != 0.0 {
                    sprite.bounds.origin.y = ScaledPixels(p.base_origin_y.0 + dy * p.scale_factor);
                }
            }
        }
        for p in &self.subpixel_pulses {
            if let Some(sprite) = self.subpixel_sprites.get_mut(p.index) {
                let (alpha, dy) = p.pulse.eval(elapsed_secs);
                sprite.color = p.base_color.opacity(alpha);
                if p.pulse.bounce_y_px != 0.0 {
                    sprite.bounds.origin.y = ScaledPixels(p.base_origin_y.0 + dy * p.scale_factor);
                }
            }
        }
        for p in &self.shadow_pulses {
            if let Some(shadow) = self.shadows.get_mut(p.index) {
                let (alpha, dy) = p.pulse.eval(elapsed_secs);
                shadow.color = p.base_color.opacity(alpha);
                if p.pulse.bounce_y_px != 0.0 {
                    let off = dy * p.scale_factor;
                    shadow.bounds.origin.y = ScaledPixels(p.base_origin_y.0 + off);
                    shadow.shape_bounds.origin.y = ScaledPixels(p.base_shape_origin_y.0 + off);
                }
            }
        }
        for p in &self.underline_pulses {
            if let Some(underline) = self.underlines.get_mut(p.index) {
                let (alpha, dy) = p.pulse.eval(elapsed_secs);
                underline.color = p.base_color.opacity(alpha);
                if p.pulse.bounce_y_px != 0.0 {
                    underline.bounds.origin.y =
                        ScaledPixels(p.base_origin_y.0 + dy * p.scale_factor);
                }
            }
        }
        for p in &self.polychrome_pulses {
            if let Some(sprite) = self.polychrome_sprites.get_mut(p.index) {
                let (alpha, dy) = p.pulse.eval(elapsed_secs);
                sprite.opacity = p.base_opacity * alpha;
                if p.pulse.bounce_y_px != 0.0 {
                    sprite.bounds.origin.y = ScaledPixels(p.base_origin_y.0 + dy * p.scale_factor);
                }
            }
        }
    }

    pub fn len(&self) -> usize {
        self.total_op_len
    }

    pub fn push_layer(&mut self) {
        self.layer_stack.push(self.layers.len());
        self.layers.push_back(Layer {
            primitives: SmallVec::new(),
            bounds: Bounds::default(),
            max_kind: PrimitiveKind::Shadow,
            max_shared_kind: PrimitiveKind::NativeView,
            has_native_view: false,
        });
        self.push_raw_op(PaintOperation::StartLayer);
    }

    pub fn pop_layer(&mut self) {
        self.layer_stack.pop();
        if self.layer_stack.is_empty() {
            while let Some(layer) = self.layers.pop_front() {
                self.insert_layer(layer);
            }
        }
        self.push_raw_op(PaintOperation::EndLayer);
    }

    fn insert_layer(&mut self, layer: Layer) {
        if layer.primitives.is_empty() {
            return;
        }
        if layer.has_native_view {
            self.insert_layer_around_native_views(layer);
            return;
        }
        let order = self.order_offset
            + self
                .primitive_bounds
                .insert(layer.bounds, layer.max_kind, layer.max_shared_kind);
        for index in layer.primitives.into_iter().flatten() {
            if let PaintOperation::Primitive(primitive) = &self.paint_operations[index] {
                let primitive = primitive.clone();
                self.push_primitive(primitive, order);
            }
        }
    }

    /// Inserts a layer that a native view was painted in.
    ///
    /// A layer's primitives share one place in the drawing order, where they
    /// are drawn by kind and not in the order they were painted. A native
    /// view erases what is drawn before it, so the layer is inserted in parts:
    /// what was painted before each view, the view, and what was painted after.
    fn insert_layer_around_native_views(&mut self, layer: Layer) {
        let mut part = Vec::new();
        for index in layer.primitives.into_iter().flatten() {
            let PaintOperation::Primitive(primitive) = &self.paint_operations[index] else {
                continue;
            };
            let primitive = primitive.clone();
            if primitive.kind() == PrimitiveKind::NativeView {
                self.insert_layer_part(std::mem::take(&mut part));
                self.insert_layer_part(vec![primitive]);
            } else {
                part.push(primitive);
            }
        }
        self.insert_layer_part(part);
    }

    fn insert_layer_part(&mut self, primitives: Vec<Primitive>) {
        let Some(first) = primitives.first() else {
            return;
        };
        let mut bounds = first.clipped_bounds();
        let mut max_kind = PrimitiveKind::Shadow;
        let mut max_shared_kind = PrimitiveKind::NativeView;
        for primitive in &primitives {
            let kind = primitive.kind();
            bounds = bounds.join(&primitive.clipped_bounds());
            max_kind = max_kind.max(kind);
            max_shared_kind = max_shared_kind.min(kind.max_shared_kind());
        }
        let order = self.order_offset
            + self
                .primitive_bounds
                .insert(bounds, max_kind, max_shared_kind);
        for primitive in primitives {
            self.push_primitive(primitive, order);
        }
    }

    pub fn insert_primitive(&mut self, primitive: impl Into<Primitive>) {
        self.try_insert_primitive(primitive.into());
    }

    /// Returns whether the primitive was kept, rather than clipped away.
    fn try_insert_primitive(&mut self, primitive: Primitive) -> bool {
        let clipped_bounds = primitive.clipped_bounds();
        if clipped_bounds.is_empty() {
            return false;
        }

        let kind = primitive.kind();
        if let Some(&layer) = self.layer_stack.last()
            && let Some(layer) = self.layers.get_mut(layer)
        {
            layer.bounds = layer.bounds.join(&clipped_bounds);
            layer.max_kind = layer.max_kind.max(kind);
            layer.max_shared_kind = layer.max_shared_kind.min(kind.max_shared_kind());
            layer.has_native_view |= kind == PrimitiveKind::NativeView;
            let index = self.paint_operations.len();
            match layer.primitives.last_mut() {
                Some(range) if range.end == index => range.end += 1,
                _ => layer.primitives.push(index..index + 1),
            }
        } else {
            let order = self.order_offset
                + self
                    .primitive_bounds
                    .insert(clipped_bounds, kind, kind.max_shared_kind());
            self.push_primitive(primitive.clone(), order);
        }
        self.push_raw_op(PaintOperation::Primitive(primitive));
        true
    }

    fn push_primitive(&mut self, primitive: Primitive, order: DrawOrder) {
        let active_pulse = self.pulse_stack.last().copied();
        match primitive {
            Primitive::Shadow(shadow) => {
                let index = self.shadows.len();
                if let Some((pulse, scale_factor)) = active_pulse {
                    self.shadow_pulses.push(ShadowPulse {
                        pulse,
                        scale_factor,
                        base_color: shadow.color,
                        base_origin_y: shadow.bounds.origin.y,
                        base_shape_origin_y: shadow.shape_bounds.origin.y,
                        index,
                    });
                }
                self.shadows.push(Shadow { order, ..shadow });
            }
            Primitive::Quad(quad) => {
                let index = self.quads.len();
                if let Some((pulse, scale_factor)) = active_pulse {
                    let base_mask_left = quad.content_mask.bounds.left();
                    let base_mask_right = quad.content_mask.bounds.right();
                    self.quad_pulses.push(QuadPulse {
                        pulse,
                        scale_factor,
                        base_bg: quad.background,
                        base_border: quad.border_color,
                        base_origin_x: quad.bounds.origin.x,
                        base_origin_y: quad.bounds.origin.y,
                        base_width: quad.bounds.size.width,
                        base_mask_left,
                        base_mask_right,
                        index,
                    });
                }
                self.quads.push(Quad { order, ..quad });
            }
            Primitive::Path(mut path) => {
                path.order = order;
                self.paths.push(path);
            }
            Primitive::Underline(underline) => {
                let index = self.underlines.len();
                if let Some((pulse, scale_factor)) = active_pulse {
                    self.underline_pulses.push(UnderlinePulse {
                        pulse,
                        scale_factor,
                        base_color: underline.color,
                        base_origin_y: underline.bounds.origin.y,
                        index,
                    });
                }
                self.underlines.push(Underline { order, ..underline });
            }
            Primitive::MonochromeSprite(sprite) => {
                let index = self.monochrome_sprites.len();
                if let Some((pulse, scale_factor)) = active_pulse {
                    self.mono_pulses.push(SpritePulse {
                        pulse,
                        scale_factor,
                        base_color: sprite.color,
                        base_origin_y: sprite.bounds.origin.y,
                        index,
                    });
                }
                self.monochrome_sprites
                    .push(MonochromeSprite { order, ..sprite });
            }
            Primitive::SubpixelSprite(sprite) => {
                let index = self.subpixel_sprites.len();
                if let Some((pulse, scale_factor)) = active_pulse {
                    self.subpixel_pulses.push(SpritePulse {
                        pulse,
                        scale_factor,
                        base_color: sprite.color,
                        base_origin_y: sprite.bounds.origin.y,
                        index,
                    });
                }
                self.subpixel_sprites
                    .push(SubpixelSprite { order, ..sprite });
            }
            Primitive::PolychromeSprite(sprite) => {
                let index = self.polychrome_sprites.len();
                if let Some((pulse, scale_factor)) = active_pulse {
                    self.polychrome_pulses.push(PolychromePulse {
                        pulse,
                        scale_factor,
                        base_opacity: sprite.opacity,
                        base_origin_y: sprite.bounds.origin.y,
                        index,
                    });
                }
                self.polychrome_sprites
                    .push(PolychromeSprite { order, ..sprite });
            }
            Primitive::Surface(mut surface) => {
                surface.order = order;
                self.surfaces.push(surface);
            }
            Primitive::NativeView(native_view) => self.native_views.push(PaintNativeView {
                order,
                ..native_view
            }),
        }
    }

    pub fn replay(&mut self, range: Range<usize>, prev_scene: &Scene) {
        if self.layer_stack.is_empty()
            && self.pulse_stack.is_empty()
            && let Some(entry) = prev_scene.chunks.iter().rev().find(|c| c.op_range == range)
        {
            if crate::is_frame_bench_enabled() {
                crate::record_bench_chunk_replay();
            }
            self.flush_unsealed_barrier();
            let chunk = &entry.chunk;
            let shift = self.order_offset;
            let base = self.counts();
            let cur_op_start = self.total_op_len;

            self.shadows.extend_from_slice(&chunk.shadows);
            self.quads.extend_from_slice(&chunk.quads);
            self.paths.extend(chunk.paths.iter().cloned());
            self.underlines.extend_from_slice(&chunk.underlines);
            self.monochrome_sprites
                .extend_from_slice(&chunk.monochrome_sprites);
            self.subpixel_sprites
                .extend_from_slice(&chunk.subpixel_sprites);
            self.polychrome_sprites
                .extend_from_slice(&chunk.polychrome_sprites);
            self.surfaces.extend(chunk.surfaces.iter().cloned());

            if shift != 0 {
                for s in &mut self.shadows[base.shadows..] {
                    s.order += shift;
                }
                for q in &mut self.quads[base.quads..] {
                    q.order += shift;
                }
                for p in &mut self.paths[base.paths..] {
                    p.order += shift;
                }
                for u in &mut self.underlines[base.underlines..] {
                    u.order += shift;
                }
                for s in &mut self.monochrome_sprites[base.monochrome_sprites..] {
                    s.order += shift;
                }
                for s in &mut self.subpixel_sprites[base.subpixel_sprites..] {
                    s.order += shift;
                }
                for s in &mut self.polychrome_sprites[base.polychrome_sprites..] {
                    s.order += shift;
                }
                for s in &mut self.surfaces[base.surfaces..] {
                    s.order += shift;
                }
            }

            let qp_base = self.quad_pulses.len();
            self.quad_pulses.extend_from_slice(&chunk.quad_pulses);
            if base.quads != 0 {
                for p in &mut self.quad_pulses[qp_base..] {
                    p.index += base.quads;
                }
            }
            let mp_base = self.mono_pulses.len();
            self.mono_pulses.extend_from_slice(&chunk.mono_pulses);
            if base.monochrome_sprites != 0 {
                for p in &mut self.mono_pulses[mp_base..] {
                    p.index += base.monochrome_sprites;
                }
            }
            let sp_base = self.subpixel_pulses.len();
            self.subpixel_pulses
                .extend_from_slice(&chunk.subpixel_pulses);
            if base.subpixel_sprites != 0 {
                for p in &mut self.subpixel_pulses[sp_base..] {
                    p.index += base.subpixel_sprites;
                }
            }
            let shp_base = self.shadow_pulses.len();
            self.shadow_pulses.extend_from_slice(&chunk.shadow_pulses);
            if base.shadows != 0 {
                for p in &mut self.shadow_pulses[shp_base..] {
                    p.index += base.shadows;
                }
            }
            let up_base = self.underline_pulses.len();
            self.underline_pulses
                .extend_from_slice(&chunk.underline_pulses);
            if base.underlines != 0 {
                for p in &mut self.underline_pulses[up_base..] {
                    p.index += base.underlines;
                }
            }
            let pp_base = self.polychrome_pulses.len();
            self.polychrome_pulses
                .extend_from_slice(&chunk.polychrome_pulses);
            if base.polychrome_sprites != 0 {
                for p in &mut self.polychrome_pulses[pp_base..] {
                    p.index += base.polychrome_sprites;
                }
            }

            self.order_offset = shift + chunk.order_span;
            self.sorted_counts = self.counts();
            for sub in &chunk.sub_chunks {
                self.chunks.push(SceneChunkEntry {
                    op_range: (cur_op_start + sub.op_range.start)
                        ..(cur_op_start + sub.op_range.end),
                    chunk: Rc::clone(&sub.chunk),
                });
            }
            self.chunks.push(SceneChunkEntry {
                op_range: cur_op_start..(cur_op_start + chunk.op_len),
                chunk: Rc::clone(chunk),
            });
            self.op_segments.push(OpSegment::Chunk {
                op_range: cur_op_start..(cur_op_start + chunk.op_len),
                chunk: Rc::clone(chunk),
            });
            self.total_op_len += chunk.op_len;
            return;
        }
        if crate::is_frame_bench_enabled() {
            crate::record_bench_slow_replay((range.end - range.start) as u64);
        }
        self.replay_op_segments(
            range,
            &prev_scene.paint_operations,
            &prev_scene.op_segments,
            &prev_scene.animations,
        );
    }

    fn replay_op_segments(
        &mut self,
        range: Range<usize>,
        raw_ops: &[PaintOperation],
        segments: &[OpSegment],
        animations: &[SpriteAnimation],
    ) {
        for seg in segments {
            let r = seg.op_range();
            if r.end <= range.start || r.start >= range.end {
                continue;
            }
            let s = r.start.max(range.start);
            let e = r.end.min(range.end);
            match seg {
                OpSegment::Raw {
                    op_range,
                    raw_start,
                } => {
                    let src_start = raw_start + (s - op_range.start);
                    for op in &raw_ops[src_start..(src_start + (e - s))] {
                        self.replay_single_op(op, animations);
                    }
                }
                OpSegment::Chunk { op_range, chunk } => {
                    let sub_range = (s - op_range.start)..(e - op_range.start);
                    self.replay_op_segments(sub_range, &chunk.raw_ops, &chunk.op_segments, &[]);
                }
            }
        }
    }

    #[inline]
    fn replay_single_op(&mut self, op: &PaintOperation, animations: &[SpriteAnimation]) {
        match op {
            PaintOperation::Primitive(primitive) => {
                // Animation ids index the scene they were inserted into.
                if let Primitive::MonochromeSprite(sprite) = primitive
                    && let Some(animation) = animations.get(sprite.animation.0 as usize)
                {
                    self.insert_animated_sprite(*sprite, *animation);
                } else {
                    self.insert_primitive(primitive.clone());
                }
            }
            PaintOperation::StartLayer => self.push_layer(),
            PaintOperation::EndLayer => self.pop_layer(),
            PaintOperation::PushPulse(pulse, scale) => self.push_pulse(*pulse, *scale),
            PaintOperation::PopPulse => self.pop_pulse(),
        }
    }

    fn sort_primitives_from(&mut self, base: PrimitiveCounts) {
        let keys = &mut Vec::new();
        if self.shadows.len() > base.shadows {
            sort_in_place_remapping(
                &mut self.shadows[base.shadows..],
                keys,
                |shadow| (shadow.order, 0),
                base.shadows,
                &mut self.shadow_pulses,
                |p| &mut p.index,
            );
        }
        if self.quads.len() > base.quads {
            sort_in_place_remapping(
                &mut self.quads[base.quads..],
                keys,
                |quad| (quad.order, 0),
                base.quads,
                &mut self.quad_pulses,
                |p| &mut p.index,
            );
        }
        if self.paths.len() > base.paths {
            self.paths[base.paths..].sort_by_key(|path| path.order);
        }
        if self.underlines.len() > base.underlines {
            sort_in_place_remapping(
                &mut self.underlines[base.underlines..],
                keys,
                |underline| (underline.order, 0),
                base.underlines,
                &mut self.underline_pulses,
                |p| &mut p.index,
            );
        }
        if self.monochrome_sprites.len() > base.monochrome_sprites {
            sort_in_place_remapping(
                &mut self.monochrome_sprites[base.monochrome_sprites..],
                keys,
                |sprite| (sprite.order, sprite.tile.texture_id.index),
                base.monochrome_sprites,
                &mut self.mono_pulses,
                |p| &mut p.index,
            );
        }
        if self.subpixel_sprites.len() > base.subpixel_sprites {
            sort_in_place_remapping(
                &mut self.subpixel_sprites[base.subpixel_sprites..],
                keys,
                |sprite| (sprite.order, sprite.tile.texture_id.index),
                base.subpixel_sprites,
                &mut self.subpixel_pulses,
                |p| &mut p.index,
            );
        }
        if self.polychrome_sprites.len() > base.polychrome_sprites {
            sort_in_place_remapping(
                &mut self.polychrome_sprites[base.polychrome_sprites..],
                keys,
                |sprite| (sprite.order, sprite.tile.texture_id.index),
                base.polychrome_sprites,
                &mut self.polychrome_pulses,
                |p| &mut p.index,
            );
        }
        if self.surfaces.len() > base.surfaces {
            self.surfaces[base.surfaces..].sort_by_key(|surface| surface.order);
        }

        if !self.animations.is_empty() {
            for (index, sprite) in self.monochrome_sprites[base.monochrome_sprites..]
                .iter()
                .enumerate()
            {
                if let Some(animation) = self.animations.get_mut(sprite.animation.0 as usize) {
                    animation.sprite_index = base.monochrome_sprites + index;
                }
            }
        }
    }

    pub fn finish(&mut self) {
        debug_assert!(self.layer_stack.is_empty(), "unbalanced scene layers");
        let base = self.sorted_counts;
        self.sort_primitives_from(base);
        self.native_views
            .sort_by_key(|native_view| native_view.order);
        self.keep_first_painted_native_views();
    }

    /// Drops every occurrence of a native view but the one painted first,
    /// because a platform view can only be in one place.
    ///
    /// That is the occurrence whose hitbox takes the view's mouse input. It
    /// isn't always the first in the drawing order, which depends on what each
    /// occurrence overlaps.
    fn keep_first_painted_native_views(&mut self) {
        let native_views = &self.native_views;
        let is_repeated = native_views.iter().enumerate().any(|(index, native_view)| {
            native_views[..index]
                .iter()
                .any(|earlier| earlier.id == native_view.id)
        });
        if !is_repeated {
            return;
        }
        let mut first_painted: Vec<(NativeViewId, HitboxId)> = Vec::new();
        for operation in &self.paint_operations {
            if let PaintOperation::Primitive(Primitive::NativeView(native_view)) = operation
                && !first_painted.iter().any(|(id, _)| *id == native_view.id)
            {
                first_painted.push((native_view.id, native_view.hitbox_id));
            }
        }
        self.native_views
            .retain(|native_view| first_painted.contains(&(native_view.id, native_view.hitbox_id)));
    }

    #[cfg_attr(
        all(
            any(target_os = "linux", target_os = "freebsd"),
            not(any(feature = "x11", feature = "wayland"))
        ),
        allow(dead_code)
    )]
    pub fn batches(&self) -> impl Iterator<Item = PrimitiveBatch> + '_ {
        BatchIterator {
            shadows_start: 0,
            shadows_iter: self.shadows.iter().peekable(),
            quads_start: 0,
            quads_iter: self.quads.iter().peekable(),
            paths_start: 0,
            paths_iter: self.paths.iter().peekable(),
            underlines_start: 0,
            underlines_iter: self.underlines.iter().peekable(),
            monochrome_sprites_start: 0,
            monochrome_sprites_iter: self.monochrome_sprites.iter().peekable(),
            subpixel_sprites_start: 0,
            subpixel_sprites_iter: self.subpixel_sprites.iter().peekable(),
            polychrome_sprites_start: 0,
            polychrome_sprites_iter: self.polychrome_sprites.iter().peekable(),
            surfaces_start: 0,
            surfaces_iter: self.surfaces.iter().peekable(),
            native_views_start: 0,
            native_views_iter: self.native_views.iter().peekable(),
        }
    }
}

/// Sorts small `(key, index)` pairs instead of the primitives themselves, then moves each
/// primitive into place once. When `pulses` is non-empty and the slice wasn't already sorted,
/// updates each pulse entry's index (`>= base_offset`) to its post-sort position.
fn sort_in_place_remapping<T: Copy, P>(
    primitives: &mut [T],
    keys: &mut Vec<(u64, u32)>,
    key: impl Fn(&T) -> (u32, u32),
    base_offset: usize,
    pulses: &mut [P],
    mut get_index: impl FnMut(&mut P) -> &mut usize,
) {
    if primitives.is_sorted_by_key(&key) {
        return;
    }
    keys.clear();
    keys.extend(primitives.iter().enumerate().map(|(index, primitive)| {
        let (major, minor) = key(primitive);
        ((major as u64) << 32 | minor as u64, index as u32)
    }));
    keys.sort_unstable();

    if !pulses.is_empty() {
        let mut old_to_new = vec![0u32; primitives.len()];
        for (new_idx, &(_, old_idx)) in keys.iter().enumerate() {
            old_to_new[old_idx as usize] = new_idx as u32;
        }
        for pulse in pulses.iter_mut() {
            let slot = get_index(pulse);
            if *slot >= base_offset {
                *slot = base_offset + old_to_new[*slot - base_offset] as usize;
            }
        }
    }

    // `keys[target].1` is the source index for `target`. Follow each cycle of that
    // permutation, marking visited slots by pointing them at themselves.
    for start in 0..primitives.len() {
        if keys[start].1 as usize == start {
            continue;
        }
        let displaced = primitives[start];
        let mut target = start;
        loop {
            let source = keys[target].1 as usize;
            keys[target].1 = target as u32;
            if source == start {
                primitives[target] = displaced;
                break;
            }
            primitives[target] = primitives[source];
            target = source;
        }
    }
}

/// The depth step between consecutive quads in a frame with `quad_count` quads.
pub fn quad_depth_scale(quad_count: usize) -> f32 {
    let denominator = (quad_count.min((1 << 24) - 1) + 1).next_power_of_two();
    1.0 / denominator as f32
}

/// Maps a quad's index in [`Scene::quads`] to depth, with greater values closer.
pub fn quad_depth(quad_id: u32, scale: f32) -> f32 {
    ((quad_id + 1) as f32 * scale).min(1.0)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Default)]
#[cfg_attr(
    all(
        any(target_os = "linux", target_os = "freebsd"),
        not(any(feature = "x11", feature = "wayland"))
    ),
    allow(dead_code)
)]
pub(crate) enum PrimitiveKind {
    Shadow,
    #[default]
    Quad,
    Path,
    Underline,
    MonochromeSprite,
    SubpixelSprite,
    PolychromeSprite,
    Surface,
    NativeView,
}

impl PrimitiveKind {
    /// We guarantee that overlapping primitives are drawn in paint order.
    /// But, to improve GPU draw batching, the renderer sorts primitives that
    /// share a draw order by kind, then by atlas texture, and only then in
    /// paint order. So, a primitive can only share the draw order of the
    /// topmost primitive it overlaps if that primitive's kind is at most the
    /// one returned here. Otherwise, it needs a new draw order.
    fn max_shared_kind(self) -> Self {
        match self {
            Self::MonochromeSprite => Self::Underline,
            Self::SubpixelSprite => Self::MonochromeSprite,
            Self::PolychromeSprite => Self::SubpixelSprite,
            kind => kind,
        }
    }
}

#[derive(Clone)]
pub(crate) enum PaintOperation {
    Primitive(Primitive),
    StartLayer,
    EndLayer,
    PushPulse(ScenePulse, f32),
    PopPulse,
}

#[derive(Clone)]
#[expect(missing_docs)]
pub enum Primitive {
    Shadow(Shadow),
    Quad(Quad),
    Path(PaintedPath),
    Underline(Underline),
    MonochromeSprite(MonochromeSprite),
    SubpixelSprite(SubpixelSprite),
    PolychromeSprite(PolychromeSprite),
    Surface(PaintSurface),
    NativeView(PaintNativeView),
}

#[expect(missing_docs)]
impl Primitive {
    pub(crate) fn kind(&self) -> PrimitiveKind {
        match self {
            Primitive::Shadow(_) => PrimitiveKind::Shadow,
            Primitive::Quad(_) => PrimitiveKind::Quad,
            Primitive::Path(_) => PrimitiveKind::Path,
            Primitive::Underline(_) => PrimitiveKind::Underline,
            Primitive::MonochromeSprite(_) => PrimitiveKind::MonochromeSprite,
            Primitive::SubpixelSprite(_) => PrimitiveKind::SubpixelSprite,
            Primitive::PolychromeSprite(_) => PrimitiveKind::PolychromeSprite,
            Primitive::Surface(_) => PrimitiveKind::Surface,
            Primitive::NativeView(_) => PrimitiveKind::NativeView,
        }
    }

    pub fn bounds(&self) -> &Bounds<ScaledPixels> {
        match self {
            Primitive::Shadow(shadow) => &shadow.bounds,
            Primitive::Quad(quad) => &quad.bounds,
            Primitive::Path(path) => &path.bounds,
            Primitive::Underline(underline) => &underline.bounds,
            Primitive::MonochromeSprite(sprite) => &sprite.bounds,
            Primitive::SubpixelSprite(sprite) => &sprite.bounds,
            Primitive::PolychromeSprite(sprite) => &sprite.bounds,
            Primitive::Surface(surface) => &surface.bounds,
            Primitive::NativeView(native_view) => &native_view.bounds,
        }
    }

    fn transformation(&self) -> TransformationMatrix {
        match self {
            Primitive::MonochromeSprite(sprite) => sprite.transformation,
            Primitive::SubpixelSprite(sprite) => sprite.transformation,
            _ => TransformationMatrix::unit(),
        }
    }

    fn clipped_bounds(&self) -> Bounds<ScaledPixels> {
        self.transformation()
            .transform_bounds(*self.bounds())
            .intersect(&self.content_mask().bounds)
    }

    pub fn content_mask(&self) -> &ContentMask<ScaledPixels> {
        match self {
            Primitive::Shadow(shadow) => &shadow.content_mask,
            Primitive::Quad(quad) => &quad.content_mask,
            Primitive::Path(path) => &path.paint.content_mask,
            Primitive::Underline(underline) => &underline.content_mask,
            Primitive::MonochromeSprite(sprite) => &sprite.content_mask,
            Primitive::SubpixelSprite(sprite) => &sprite.content_mask,
            Primitive::PolychromeSprite(sprite) => &sprite.content_mask,
            Primitive::Surface(surface) => &surface.content_mask,
            Primitive::NativeView(native_view) => &native_view.content_mask,
        }
    }
}

#[cfg_attr(
    all(
        any(target_os = "linux", target_os = "freebsd"),
        not(any(feature = "x11", feature = "wayland"))
    ),
    allow(dead_code)
)]
struct BatchIterator<'a> {
    shadows_start: usize,
    shadows_iter: Peekable<slice::Iter<'a, Shadow>>,
    quads_start: usize,
    quads_iter: Peekable<slice::Iter<'a, Quad>>,
    paths_start: usize,
    paths_iter: Peekable<slice::Iter<'a, PaintedPath>>,
    underlines_start: usize,
    underlines_iter: Peekable<slice::Iter<'a, Underline>>,
    monochrome_sprites_start: usize,
    monochrome_sprites_iter: Peekable<slice::Iter<'a, MonochromeSprite>>,
    subpixel_sprites_start: usize,
    subpixel_sprites_iter: Peekable<slice::Iter<'a, SubpixelSprite>>,
    polychrome_sprites_start: usize,
    polychrome_sprites_iter: Peekable<slice::Iter<'a, PolychromeSprite>>,
    surfaces_start: usize,
    surfaces_iter: Peekable<slice::Iter<'a, PaintSurface>>,
    native_views_start: usize,
    native_views_iter: Peekable<slice::Iter<'a, PaintNativeView>>,
}

impl<'a> Iterator for BatchIterator<'a> {
    type Item = PrimitiveBatch;

    fn next(&mut self) -> Option<Self::Item> {
        let mut orders_and_kinds = [
            (
                self.shadows_iter.peek().map(|s| s.order),
                PrimitiveKind::Shadow,
            ),
            (self.quads_iter.peek().map(|q| q.order), PrimitiveKind::Quad),
            (
                self.paths_iter.peek().map(|path| path.order),
                PrimitiveKind::Path,
            ),
            (
                self.underlines_iter.peek().map(|u| u.order),
                PrimitiveKind::Underline,
            ),
            (
                self.monochrome_sprites_iter.peek().map(|s| s.order),
                PrimitiveKind::MonochromeSprite,
            ),
            (
                self.subpixel_sprites_iter.peek().map(|s| s.order),
                PrimitiveKind::SubpixelSprite,
            ),
            (
                self.polychrome_sprites_iter.peek().map(|s| s.order),
                PrimitiveKind::PolychromeSprite,
            ),
            (
                self.surfaces_iter.peek().map(|s| s.order),
                PrimitiveKind::Surface,
            ),
            (
                self.native_views_iter
                    .peek()
                    .map(|native_view| native_view.order),
                PrimitiveKind::NativeView,
            ),
        ];
        orders_and_kinds.sort_by_key(|(order, kind)| (order.unwrap_or(u32::MAX), *kind));

        let first = orders_and_kinds[0];
        let second = orders_and_kinds[1];
        let (batch_kind, max_order_and_kind) = if first.0.is_some() {
            (first.1, (second.0.unwrap_or(u32::MAX), second.1))
        } else {
            return None;
        };

        match batch_kind {
            PrimitiveKind::Shadow => {
                let shadows_start = self.shadows_start;
                let mut shadows_end = shadows_start + 1;
                self.shadows_iter.next();
                while self
                    .shadows_iter
                    .next_if(|shadow| (shadow.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    shadows_end += 1;
                }
                self.shadows_start = shadows_end;
                Some(PrimitiveBatch::Shadows(shadows_start..shadows_end))
            }
            PrimitiveKind::Quad => {
                let quads_start = self.quads_start;
                let mut quads_end = quads_start + 1;
                self.quads_iter.next();
                while self
                    .quads_iter
                    .next_if(|quad| (quad.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    quads_end += 1;
                }
                self.quads_start = quads_end;
                Some(PrimitiveBatch::Quads(quads_start..quads_end))
            }
            PrimitiveKind::Path => {
                let paths_start = self.paths_start;
                let mut paths_end = paths_start + 1;
                self.paths_iter.next();
                while self
                    .paths_iter
                    .next_if(|path| (path.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    paths_end += 1;
                }
                self.paths_start = paths_end;
                Some(PrimitiveBatch::Paths(paths_start..paths_end))
            }
            PrimitiveKind::Underline => {
                let underlines_start = self.underlines_start;
                let mut underlines_end = underlines_start + 1;
                self.underlines_iter.next();
                while self
                    .underlines_iter
                    .next_if(|underline| (underline.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    underlines_end += 1;
                }
                self.underlines_start = underlines_end;
                Some(PrimitiveBatch::Underlines(underlines_start..underlines_end))
            }
            PrimitiveKind::MonochromeSprite => {
                let texture_id = self.monochrome_sprites_iter.peek().unwrap().tile.texture_id;
                let sprites_start = self.monochrome_sprites_start;
                let mut sprites_end = sprites_start + 1;
                self.monochrome_sprites_iter.next();
                while self
                    .monochrome_sprites_iter
                    .next_if(|sprite| {
                        (sprite.order, batch_kind) < max_order_and_kind
                            && sprite.tile.texture_id == texture_id
                    })
                    .is_some()
                {
                    sprites_end += 1;
                }
                self.monochrome_sprites_start = sprites_end;
                Some(PrimitiveBatch::MonochromeSprites {
                    texture_id,
                    range: sprites_start..sprites_end,
                })
            }
            PrimitiveKind::SubpixelSprite => {
                let texture_id = self.subpixel_sprites_iter.peek().unwrap().tile.texture_id;
                let sprites_start = self.subpixel_sprites_start;
                let mut sprites_end = sprites_start + 1;
                self.subpixel_sprites_iter.next();
                while self
                    .subpixel_sprites_iter
                    .next_if(|sprite| {
                        (sprite.order, batch_kind) < max_order_and_kind
                            && sprite.tile.texture_id == texture_id
                    })
                    .is_some()
                {
                    sprites_end += 1;
                }
                self.subpixel_sprites_start = sprites_end;
                Some(PrimitiveBatch::SubpixelSprites {
                    texture_id,
                    range: sprites_start..sprites_end,
                })
            }
            PrimitiveKind::PolychromeSprite => {
                let texture_id = self.polychrome_sprites_iter.peek().unwrap().tile.texture_id;
                let sprites_start = self.polychrome_sprites_start;
                let mut sprites_end = sprites_start + 1;
                self.polychrome_sprites_iter.next();
                while self
                    .polychrome_sprites_iter
                    .next_if(|sprite| {
                        (sprite.order, batch_kind) < max_order_and_kind
                            && sprite.tile.texture_id == texture_id
                    })
                    .is_some()
                {
                    sprites_end += 1;
                }
                self.polychrome_sprites_start = sprites_end;
                Some(PrimitiveBatch::PolychromeSprites {
                    texture_id,
                    range: sprites_start..sprites_end,
                })
            }
            PrimitiveKind::Surface => {
                let surfaces_start = self.surfaces_start;
                let mut surfaces_end = surfaces_start + 1;
                self.surfaces_iter.next();
                while self
                    .surfaces_iter
                    .next_if(|surface| (surface.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    surfaces_end += 1;
                }
                self.surfaces_start = surfaces_end;
                Some(PrimitiveBatch::Surfaces(surfaces_start..surfaces_end))
            }
            PrimitiveKind::NativeView => {
                let native_views_start = self.native_views_start;
                let mut native_views_end = native_views_start + 1;
                self.native_views_iter.next();
                while self
                    .native_views_iter
                    .next_if(|native_view| (native_view.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    native_views_end += 1;
                }
                self.native_views_start = native_views_end;
                Some(PrimitiveBatch::NativeViews(
                    native_views_start..native_views_end,
                ))
            }
        }
    }
}

#[derive(Debug)]
#[cfg_attr(
    all(
        any(target_os = "linux", target_os = "freebsd"),
        not(any(feature = "x11", feature = "wayland"))
    ),
    allow(dead_code)
)]
#[allow(missing_docs)]
pub enum PrimitiveBatch {
    Shadows(Range<usize>),
    Quads(Range<usize>),
    Paths(Range<usize>),
    Underlines(Range<usize>),
    MonochromeSprites {
        texture_id: AtlasTextureId,
        range: Range<usize>,
    },
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    SubpixelSprites {
        texture_id: AtlasTextureId,
        range: Range<usize>,
    },
    PolychromeSprites {
        texture_id: AtlasTextureId,
        range: Range<usize>,
    },
    Surfaces(Range<usize>),
    NativeViews(Range<usize>),
}

impl PrimitiveBatch {
    #[expect(missing_docs)]
    pub fn label(&self) -> String {
        match self {
            Self::Shadows(range) => format!("shadows ({})", range.len()),
            Self::Quads(range) => format!("quads ({})", range.len()),
            Self::Paths(range) => format!("paths ({})", range.len()),
            Self::Underlines(range) => format!("underlines ({})", range.len()),
            Self::MonochromeSprites { texture_id, range } => {
                format!(
                    "monochrome sprites ({}) on atlas {}",
                    range.len(),
                    texture_id.index
                )
            }
            Self::SubpixelSprites { texture_id, range } => {
                format!(
                    "subpixel sprites ({}) on atlas {}",
                    range.len(),
                    texture_id.index
                )
            }
            Self::PolychromeSprites { texture_id, range } => {
                format!(
                    "polychrome sprites ({}) on atlas {}",
                    range.len(),
                    texture_id.index
                )
            }
            Self::Surfaces(range) => format!("surfaces ({})", range.len()),
            Self::NativeViews(range) => format!("native views ({})", range.len()),
        }
    }
}

#[derive(Default, Debug, Copy, Clone)]
#[repr(C)]
#[expect(missing_docs)]
pub struct Quad {
    pub order: DrawOrder,
    pub border_style: BorderStyle,
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub background: Background,
    pub border_color: Hsla,
    pub corner_radii: Corners<ScaledPixels>,
    pub border_widths: Edges<ScaledPixels>,
}

impl From<Quad> for Primitive {
    fn from(quad: Quad) -> Self {
        Primitive::Quad(quad)
    }
}

#[derive(Debug, Copy, Clone)]
#[repr(C)]
#[expect(missing_docs)]
pub struct Underline {
    pub order: DrawOrder,
    pub pad: u32, // align to 8 bytes
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub color: Hsla,
    pub thickness: ScaledPixels,
    pub wavy: PaddedBool32,
}

impl From<Underline> for Primitive {
    fn from(underline: Underline) -> Self {
        Primitive::Underline(underline)
    }
}

#[derive(Debug, Copy, Clone)]
#[repr(C)]
#[expect(missing_docs)]
pub struct Shadow {
    pub order: DrawOrder,
    pub blur_radius: ScaledPixels,
    pub bounds: Bounds<ScaledPixels>,
    pub corner_radii: Corners<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub color: Hsla,
    pub shape_bounds: Bounds<ScaledPixels>,
    pub shape_corner_radii: Corners<ScaledPixels>,
    pub inset: PaddedBool32,
    pub pad: u32, // align to 8 bytes
}

impl From<Shadow> for Primitive {
    fn from(shadow: Shadow) -> Self {
        Primitive::Shadow(shadow)
    }
}

/// The style of a border.
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[repr(C)]
pub enum BorderStyle {
    /// A solid border.
    #[default]
    Solid = 0,
    /// A dashed border.
    Dashed = 1,
}

/// A data type representing a 2 dimensional transformation that can be applied to an element.
#[derive(Debug, Clone, Copy, PartialEq)]
#[repr(C)]
pub struct TransformationMatrix {
    /// 2x2 matrix containing rotation and scale,
    /// stored row-major
    pub rotation_scale: [[f32; 2]; 2],
    /// translation vector
    pub translation: [f32; 2],
}

impl Eq for TransformationMatrix {}

impl TransformationMatrix {
    /// The unit matrix, has no effect.
    pub fn unit() -> Self {
        Self {
            rotation_scale: [[1.0, 0.0], [0.0, 1.0]],
            translation: [0.0, 0.0],
        }
    }

    /// Move the origin by a given point
    pub fn translate(self, point: Point<ScaledPixels>) -> Self {
        self.compose(Self {
            rotation_scale: [[1.0, 0.0], [0.0, 1.0]],
            translation: [point.x.0, point.y.0],
        })
    }

    /// Clockwise rotation in radians around the origin
    pub fn rotate(self, angle: Radians) -> Self {
        self.compose(Self {
            rotation_scale: [
                [angle.0.cos(), -angle.0.sin()],
                [angle.0.sin(), angle.0.cos()],
            ],
            translation: [0.0, 0.0],
        })
    }

    /// Scale around the origin
    pub fn scale(self, size: Size<f32>) -> Self {
        self.compose(Self {
            rotation_scale: [[size.width, 0.0], [0.0, size.height]],
            translation: [0.0, 0.0],
        })
    }

    /// Perform matrix multiplication with another transformation
    /// to produce a new transformation that is the result of
    /// applying both transformations: first, `other`, then `self`.
    #[inline]
    pub fn compose(self, other: TransformationMatrix) -> TransformationMatrix {
        if other == Self::unit() {
            return self;
        }
        // Perform matrix multiplication
        TransformationMatrix {
            rotation_scale: [
                [
                    self.rotation_scale[0][0] * other.rotation_scale[0][0]
                        + self.rotation_scale[0][1] * other.rotation_scale[1][0],
                    self.rotation_scale[0][0] * other.rotation_scale[0][1]
                        + self.rotation_scale[0][1] * other.rotation_scale[1][1],
                ],
                [
                    self.rotation_scale[1][0] * other.rotation_scale[0][0]
                        + self.rotation_scale[1][1] * other.rotation_scale[1][0],
                    self.rotation_scale[1][0] * other.rotation_scale[0][1]
                        + self.rotation_scale[1][1] * other.rotation_scale[1][1],
                ],
            ],
            translation: [
                self.translation[0]
                    + self.rotation_scale[0][0] * other.translation[0]
                    + self.rotation_scale[0][1] * other.translation[1],
                self.translation[1]
                    + self.rotation_scale[1][0] * other.translation[0]
                    + self.rotation_scale[1][1] * other.translation[1],
            ],
        }
    }

    /// The smallest bounds that contain `bounds` once it is transformed.
    pub(crate) fn transform_bounds(&self, bounds: Bounds<ScaledPixels>) -> Bounds<ScaledPixels> {
        if *self == Self::unit() {
            return bounds;
        }
        let [[xx, xy], [yx, yy]] = self.rotation_scale;
        let [translate_x, translate_y] = self.translation;
        let corners = [
            bounds.origin,
            bounds.top_right(),
            bounds.bottom_left(),
            bounds.bottom_right(),
        ]
        .map(|corner| {
            Point::new(
                ScaledPixels(xx * corner.x.0 + xy * corner.y.0 + translate_x),
                ScaledPixels(yx * corner.x.0 + yy * corner.y.0 + translate_y),
            )
        });
        let [first, rest @ ..] = corners;
        let top_left = rest.iter().fold(first, |min, corner| min.min(corner));
        let bottom_right = rest.iter().fold(first, |max, corner| max.max(corner));
        Bounds::from_corners(top_left, bottom_right)
    }

    /// Apply transformation to a point, mainly useful for debugging
    pub fn apply(&self, point: Point<Pixels>) -> Point<Pixels> {
        let input = [point.x.0, point.y.0];
        let mut output = self.translation;
        for (i, output_cell) in output.iter_mut().enumerate() {
            for (k, input_cell) in input.iter().enumerate() {
                *output_cell += self.rotation_scale[i][k] * *input_cell;
            }
        }
        Point::new(output[0].into(), output[1].into())
    }
}

impl Default for TransformationMatrix {
    fn default() -> Self {
        Self::unit()
    }
}

#[derive(Copy, Clone, Debug)]
#[repr(C)]
#[expect(missing_docs)]
pub struct MonochromeSprite {
    pub order: DrawOrder,
    pub animation: SpriteAnimationId,
    pub tile: AtlasTile,
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub color: Hsla,
    pub transformation: TransformationMatrix,
}

/// Refers to an animation of the scene a sprite is inserted into.
///
/// A single `u32` so it fits the sprite's existing padding and leaves the
/// instance layout unchanged on every backend; renderers ignore it.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[repr(transparent)]
pub struct SpriteAnimationId(u32);

impl SpriteAnimationId {
    /// No animation.
    pub const NONE: Self = Self(u32::MAX);
}

impl Default for SpriteAnimationId {
    fn default() -> Self {
        Self::NONE
    }
}

/// A [`TimedTransformation`] the window applies to a sprite right before
/// every present, so the scene can be presented again without being redrawn.
#[derive(Copy, Clone, Debug)]
pub(crate) struct SpriteAnimation {
    transformation: TimedTransformation,
    center: Point<Pixels>,
    scale_factor: f32,
    base_color: Hsla,
    sprite_index: usize,
}

impl SpriteAnimation {
    pub(crate) fn new(
        transformation: TimedTransformation,
        center: Point<Pixels>,
        scale_factor: f32,
    ) -> Self {
        Self {
            transformation,
            center,
            scale_factor,
            base_color: Hsla::default(),
            sprite_index: usize::MAX,
        }
    }
}

impl From<MonochromeSprite> for Primitive {
    fn from(sprite: MonochromeSprite) -> Self {
        Primitive::MonochromeSprite(sprite)
    }
}

#[derive(Copy, Clone, Debug)]
#[repr(C)]
#[expect(missing_docs)]
pub struct SubpixelSprite {
    pub order: DrawOrder,
    pub pad: u32, // align to 8 bytes
    pub tile: AtlasTile,
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub color: Hsla,
    pub transformation: TransformationMatrix,
}

impl From<SubpixelSprite> for Primitive {
    fn from(sprite: SubpixelSprite) -> Self {
        Primitive::SubpixelSprite(sprite)
    }
}

#[derive(Copy, Clone, Debug)]
#[repr(C)]
#[expect(missing_docs)]
pub struct PolychromeSprite {
    pub order: DrawOrder,
    pub pad: u32,
    pub tile: AtlasTile,
    pub grayscale: PaddedBool32,
    pub opacity: f32,
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub corner_radii: Corners<ScaledPixels>,
}

impl From<PolychromeSprite> for Primitive {
    fn from(sprite: PolychromeSprite) -> Self {
        Primitive::PolychromeSprite(sprite)
    }
}

#[derive(Clone, Debug)]
#[allow(missing_docs)]
pub struct PaintSurface {
    pub order: DrawOrder,
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    pub image_buffer: objc2_core_foundation::CFRetained<objc2_core_video::CVPixelBuffer>,
}

impl From<PaintSurface> for Primitive {
    fn from(surface: PaintSurface) -> Self {
        Primitive::Surface(surface)
    }
}

/// Where a platform view shows through the scene.
///
/// The view sits beneath the window's rendered content, so the renderer
/// erases everything painted earlier within these bounds, and everything
/// painted later covers the view. The view is therefore treated as opaque.
#[derive(Clone, Copy, Debug)]
pub struct PaintNativeView {
    /// The view's position among the scene's other primitives.
    pub order: DrawOrder,
    /// The view these bounds belong to.
    pub id: NativeViewId,
    /// The hitbox that decides whether a mouse position reaches the view.
    pub hitbox_id: HitboxId,
    /// Where the view is laid out, before clipping.
    pub bounds: Bounds<ScaledPixels>,
    /// The clip applied to the view.
    pub content_mask: ContentMask<ScaledPixels>,
    /// The color to show where the view has not caught up with these bounds,
    /// or a transparent color for none.
    pub background: Hsla,
}

impl From<PaintNativeView> for Primitive {
    fn from(native_view: PaintNativeView) -> Self {
        Primitive::NativeView(native_view)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
#[expect(missing_docs)]
pub struct PathCurve {
    pub p0: Point<f32>,
    pub p1: Point<f32>,
    pub a: Point<f32>,
    pub b: Point<f32>,
    pub sign: f32,
    pub pad: u32, // align to 8 bytes
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
#[expect(missing_docs)]
pub struct PathPaint {
    /// The path's bounds, in device pixels.
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub color: Background,
    pub even_odd: PaddedBool32,
    pub pad: u32, // align to 8 bytes
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
#[expect(missing_docs)]
pub struct PathTile {
    pub paint: u32,
    pub curve_start: u32,
    pub curve_count: u32,
    pub backdrop: i32,
    pub top_left: Point<f32>,
    pub bottom_right: Point<f32>,
    pub reference: Point<f32>,
    pub curves_top_left: Point<f32>,
    pub curves_bottom_right: Point<f32>,
}

#[derive(Clone, Debug)]
#[expect(missing_docs)]
pub struct PaintedPath {
    order: DrawOrder,
    bounds: Bounds<ScaledPixels>,
    tiles: Rc<PathTiles>,
    paint: PathPaint,
}

#[expect(missing_docs)]
impl PaintedPath {
    /// Bins `path` into tiles, to be filled with `color` within `content_mask`.
    pub fn new(
        path: Path,
        scale_factor: f32,
        content_mask: ContentMask<Pixels>,
        color: Background,
    ) -> Self {
        let content_mask = content_mask.scale(scale_factor);
        let mut tiles = path.bin(scale_factor);
        tiles.retain_visible(content_mask.bounds);
        let paint = PathPaint {
            bounds: tiles.bounds(),
            content_mask,
            color,
            even_odd: path.even_odd().into(),
            pad: 0,
        };
        Self {
            order: 0,
            bounds: tiles.painted_bounds(),
            tiles: Rc::new(tiles),
            paint,
        }
    }

    pub fn tile_count(&self) -> usize {
        self.tiles.tiles().len()
    }

    pub fn append_to(
        &self,
        paints: &mut Vec<PathPaint>,
        curves: &mut Vec<PathCurve>,
        tiles: &mut Vec<PathTile>,
    ) {
        let paint_index = paints.len() as u32;
        let curve_start = curves.len() as u32;
        paints.push(self.paint);
        curves.extend_from_slice(self.tiles.curves());
        tiles.extend(self.tiles.tiles().iter().map(|tile| PathTile {
            paint: paint_index,
            curve_start: curve_start + tile.curve_start,
            ..*tile
        }));
    }
}

impl From<PaintedPath> for Primitive {
    fn from(path: PaintedPath) -> Self {
        Primitive::Path(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{point, size};

    fn square(x: f32) -> Bounds<ScaledPixels> {
        Bounds {
            origin: point(ScaledPixels(x), ScaledPixels(0.)),
            size: size(ScaledPixels(10.), ScaledPixels(10.)),
        }
    }

    fn quad(x: f32) -> Quad {
        Quad {
            bounds: square(x),
            content_mask: ContentMask { bounds: square(x) },
            ..Default::default()
        }
    }

    fn underline(x: f32) -> Underline {
        Underline {
            order: 0,
            pad: 0,
            bounds: square(x),
            content_mask: ContentMask { bounds: square(x) },
            color: Hsla::default(),
            thickness: ScaledPixels(1.),
            wavy: false.into(),
        }
    }

    fn batch_labels(scene: &mut Scene) -> Vec<String> {
        scene.finish();
        scene.batches().map(|batch| batch.label()).collect()
    }

    #[test]
    fn a_native_view_in_a_layer_is_covered_by_what_the_layer_paints_after_it() {
        let mut scene = Scene::default();
        scene.push_layer();
        scene.insert_primitive(quad(0.));
        scene.insert_primitive(PaintNativeView {
            order: 0,
            id: NativeViewId::for_test(1),
            hitbox_id: HitboxId::placeholder(),
            bounds: square(0.),
            content_mask: ContentMask { bounds: square(0.) },
            background: Hsla::default(),
        });
        scene.insert_primitive(quad(0.));
        // A quad beside the view shares nothing with it, so it isn't held back.
        scene.insert_primitive(quad(20.));
        scene.pop_layer();
        assert_eq!(
            batch_labels(&mut scene),
            ["quads (1)", "native views (1)", "quads (2)"]
        );
    }

    #[test]
    fn a_native_view_painted_twice_is_kept_where_it_was_painted_first() {
        let native_view = |hitbox_id: HitboxId, x: f32| PaintNativeView {
            order: 0,
            id: NativeViewId::for_test(1),
            hitbox_id,
            bounds: square(x),
            content_mask: ContentMask { bounds: square(x) },
            background: Hsla::default(),
        };
        let first_hitbox = HitboxId::placeholder();
        let second_hitbox = first_hitbox.next();
        let mut scene = Scene::default();
        // The quad can't be drawn with the underline it covers, so the first
        // occurrence, painted over both, is drawn after the second, which
        // overlaps nothing.
        scene.insert_primitive(underline(0.));
        scene.insert_primitive(quad(0.));
        scene.insert_primitive(native_view(first_hitbox, 0.));
        scene.insert_primitive(native_view(second_hitbox, 20.));
        scene.finish();

        let shown = scene
            .native_views
            .iter()
            .map(|native_view| native_view.bounds)
            .collect::<Vec<_>>();
        assert_eq!(shown, [square(0.)]);
    }

    #[test]
    fn layers_are_drawn_in_paint_order() {
        // A quad painted after a layer goes above it.
        let mut scene = Scene::default();
        scene.insert_primitive(quad(0.));
        scene.push_layer();
        scene.insert_primitive(underline(0.));
        scene.insert_primitive(underline(5.));
        scene.pop_layer();
        scene.insert_primitive(quad(5.));
        assert_eq!(
            batch_labels(&mut scene),
            ["quads (1)", "underlines (2)", "quads (1)"]
        );

        // A layer goes above the layer painted before it.
        let mut scene = Scene::default();
        scene.push_layer();
        scene.insert_primitive(underline(0.));
        scene.pop_layer();
        scene.push_layer();
        scene.insert_primitive(quad(5.));
        scene.pop_layer();
        assert_eq!(batch_labels(&mut scene), ["underlines (1)", "quads (1)"]);
    }

    #[test]
    fn nested_layers_are_drawn_above_their_parents() {
        // A layer has one draw order, so what it paints after a nested layer
        // still goes below that layer.
        let mut scene = Scene::default();
        scene.push_layer();
        scene.insert_primitive(underline(0.));
        scene.push_layer();
        scene.insert_primitive(quad(5.));
        scene.pop_layer();
        scene.insert_primitive(underline(5.));
        scene.pop_layer();
        assert_eq!(batch_labels(&mut scene), ["underlines (2)", "quads (1)"]);

        // The same holds when the nested layer shares its parent's order.
        let mut scene = Scene::default();
        scene.push_layer();
        scene.insert_primitive(quad(0.));
        scene.push_layer();
        scene.insert_primitive(quad(5.));
        scene.pop_layer();
        scene.insert_primitive(quad(8.));
        scene.pop_layer();
        assert_eq!(batch_labels(&mut scene), ["quads (3)"]);
        assert_eq!(
            scene
                .quads
                .iter()
                .map(|quad| quad.bounds)
                .collect::<Vec<_>>(),
            [square(0.), square(8.), square(5.)]
        );

        // A layer goes above the layers nested in the layer before it.
        let mut scene = Scene::default();
        scene.push_layer();
        scene.push_layer();
        scene.insert_primitive(underline(0.));
        scene.pop_layer();
        scene.pop_layer();
        scene.push_layer();
        scene.insert_primitive(quad(5.));
        scene.pop_layer();
        assert_eq!(batch_labels(&mut scene), ["underlines (1)", "quads (1)"]);
    }
}
