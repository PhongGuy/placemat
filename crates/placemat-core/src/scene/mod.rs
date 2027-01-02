//! A board turned into cached, sanitised, hand-drawn world geometry. [`Scene`] holds one entry
//! per element in paint order, answers what a view rectangle touches with a flat bounds scan,
//! and stays current only through [`Scene::invalidate`] and [`Scene::invalidate_many`], which
//! also redraw bound arrows. Text is laid out through an injected [`TextMeasure`]; [`Camera`]
//! and the view rules map world units to screen pixels and pick the detail level, dash pattern
//! and label size.
#![deny(
    clippy::indexing_slicing,
    clippy::string_slice,
    clippy::dbg_macro,
    clippy::print_stdout,
    clippy::print_stderr
)]

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::board::{Align, ArrowEnd, Board, Element, ElementId, Fill, FontFamily, Kind, ZKey};

pub(crate) mod anchor;
mod freehand;
mod hit;
mod label;
mod rough;
mod settle;
mod style;
mod view;

pub use freehand::SIZE_FACTOR as INK_SIZE_FACTOR;
pub use label::{WrappedLabel, wrapped_label};
pub use rough::{FillKey, label_size};
pub(crate) use rough::{resolve, tips};
pub use settle::{SETTLE, Settle};
pub use style::{
    HAIRLINE_PX, Paint, ROUND_CAP_MIN_PX, SetStyle, fill_of, ink_thin, round_caps, set_colour,
    set_paint, set_style, sketch_px, stroke_px,
};
pub use view::{
    Camera, DASHES_MAX, DOT_BELOW_PX, Detail, Framing, LABEL_MAX_PX, LABEL_MIN_PX, SIMPLE_BELOW_PX,
    dash_array, detail, glyph_px, label_px,
};

/// Line height as a multiple of the font size, for layout and for painting labels.
pub const LINE_HEIGHT_EM: f32 = 1.25;

/// The most arrows [`Scene::dependents`] drafts; past it, none follow until release.
// Sized to an 8 ms per-move budget; see docs/research/2026-12-02-dependents-cost.md.
pub const FOLLOW_MAX: usize = 3500;

/// Measures text for layout, so the core stays free of any font engine.
///
/// Implementations may return any `f32`; callers sanitise non-finite or negative results.
pub trait TextMeasure: Send + Sync {
    /// The advance width of one line (no line breaks) at font size `size` in `family`, in world
    /// units.
    fn line_width(&self, line: &str, size: f32, family: FontFamily) -> f32;
    /// The distance between baselines at font size `size` in `family`, in world units.
    fn line_height(&self, size: f32, family: FontFamily) -> f32;
}

/// A monospace measurer: every character advances by the same fraction of the font size, in
/// every family. Used headless and in tests, where no real font is loaded.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FixedAdvance {
    /// Width of one character, as a fraction of the font size (an em fraction).
    pub advance: f32,
    /// Distance between baselines, as a fraction of the font size.
    pub line_height: f32,
}

impl FixedAdvance {
    /// A measurer with the given character advance and line height, both em fractions.
    pub const fn new(advance: f32, line_height: f32) -> Self {
        Self {
            advance,
            line_height,
        }
    }
}

impl TextMeasure for FixedAdvance {
    // Characters, not bytes: a multi-byte character is still one glyph wide.
    fn line_width(&self, line: &str, size: f32, _: FontFamily) -> f32 {
        line.chars().count() as f32 * self.advance * size
    }

    fn line_height(&self, size: f32, _: FontFamily) -> f32 {
        self.line_height * size
    }
}

/// An axis-aligned rectangle in world units, with `x0 <= x1` and `y0 <= y1` when built by
/// [`Rect::new`].
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    /// Left edge.
    pub x0: f64,
    /// Top edge.
    pub y0: f64,
    /// Right edge.
    pub x1: f64,
    /// Bottom edge.
    pub y1: f64,
}

impl Rect {
    /// The rectangle spanning two corners given in any order; each axis is sorted.
    pub fn new(x0: f64, y0: f64, x1: f64, y1: f64) -> Self {
        Self {
            x0: x0.min(x1),
            y0: y0.min(y1),
            x1: x0.max(x1),
            y1: y0.max(y1),
        }
    }

    /// The horizontal extent.
    pub fn width(&self) -> f64 {
        self.x1 - self.x0
    }

    /// The vertical extent.
    pub fn height(&self) -> f64 {
        self.y1 - self.y0
    }

    /// Whether the closed rectangle holds `(x, y)`; points on an edge or corner count.
    pub fn contains(&self, (x, y): (f64, f64)) -> bool {
        self.x0 <= x && x <= self.x1 && self.y0 <= y && y <= self.y1
    }

    /// Whether the two closed rectangles share any point; touching edges count.
    pub fn intersects(&self, other: &Rect) -> bool {
        self.x0 <= other.x1 && other.x0 <= self.x1 && self.y0 <= other.y1 && other.y0 <= self.y1
    }

    /// The smallest rectangle covering both.
    pub fn union(&self, other: &Rect) -> Rect {
        Rect {
            x0: self.x0.min(other.x0),
            y0: self.y0.min(other.y0),
            x1: self.x1.max(other.x1),
            y1: self.y1.max(other.y1),
        }
    }
}

/// What an [`OpSet`] paints: the stroke, a solid fill, a hachure-style sketch fill, a region
/// filled in the stroke colour, a stroke that ignores the dash style, or freehand ink.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetKind {
    /// Outline strokes, painted with the element's stroke colour.
    Stroke,
    /// A closed region filled solid with the element's fill colour.
    Fill,
    /// Fill lines (hachure and friends), stroked with the element's fill colour.
    Sketch,
    /// A closed region filled solid with the element's stroke colour.
    Solid,
    /// Outline strokes in the element's stroke colour, always drawn solid whatever the
    /// element's dash style (arrowheads).
    Undashed,
    /// A closed polygon filled in the element's stroke colour by the nonzero rule, so where a
    /// stroke crosses itself stays filled (freehand ink).
    Ink,
}

/// One path command, in world units local to the element's origin.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    /// Start a new subpath at `(x, y)`.
    Move(f64, f64),
    /// A straight segment to `(x, y)`.
    Line(f64, f64),
    /// A cubic Bezier: control points `[c1x, c1y, c2x, c2y]`, then the end `[x, y]`.
    Cubic([f64; 6]),
}

/// `Op` held in f32, for a set whose every value f32 holds exactly.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Op32 {
    Move(f32, f32),
    Line(f32, f32),
    Cubic([f32; 6]),
}

/// A set's op list: f32 when every value round-trips through it, else f64. Storage is a
/// function of the values, so equal sets always share a variant and derived equality holds.
#[derive(Clone, Debug, PartialEq)]
enum Ops {
    Single(Vec<Op32>),
    Double(Vec<Op>),
}

/// Whether f32 holds `v` exactly; NaN counts, so a malformed op stays NaN and still falls back.
fn f32_exact(v: f64) -> bool {
    v.is_nan() || f64::from(v as f32) == v
}

impl Op32 {
    /// Whether every value of `op` survives the trip through f32.
    fn holds(op: &Op) -> bool {
        match op {
            Op::Move(x, y) | Op::Line(x, y) => f32_exact(*x) && f32_exact(*y),
            Op::Cubic(c) => c.iter().all(|&v| f32_exact(v)),
        }
    }

    /// `op` in f32; exact only when [`Op32::holds`] says so.
    fn narrow(op: &Op) -> Self {
        match *op {
            Op::Move(x, y) => Self::Move(x as f32, y as f32),
            Op::Line(x, y) => Self::Line(x as f32, y as f32),
            Op::Cubic(c) => Self::Cubic(c.map(|v| v as f32)),
        }
    }

    /// This op back in f64, value for value.
    fn widen(self) -> Op {
        match self {
            Self::Move(x, y) => Op::Move(x.into(), y.into()),
            Self::Line(x, y) => Op::Line(x.into(), y.into()),
            Self::Cubic(c) => Op::Cubic(c.map(f64::from)),
        }
    }
}

/// Reads either storage as f64 ops with an exact length, which a `Chain` of both would lose.
#[derive(Clone)]
enum Widen<'a> {
    Single(std::slice::Iter<'a, Op32>),
    Double(std::slice::Iter<'a, Op>),
}

impl Iterator for Widen<'_> {
    type Item = Op;

    fn next(&mut self) -> Option<Op> {
        match self {
            Self::Single(it) => it.next().map(|op| op.widen()),
            Self::Double(it) => it.next().copied(),
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        match self {
            Self::Single(it) => it.size_hint(),
            Self::Double(it) => it.size_hint(),
        }
    }
}

impl ExactSizeIterator for Widen<'_> {}

/// A run of path commands painted one way.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct OpSet {
    /// How the set is painted.
    pub kind: SetKind,
    /// The path commands, in order, read through [`OpSet::ops`].
    ops: Ops,
    /// This set's own origin relative to the element origin; `ops` are local to it.
    pub at: (f64, f64),
}

impl OpSet {
    /// A set painted as `kind` at its element's origin, holding `ops` in order.
    #[must_use]
    pub fn new(kind: SetKind, ops: Vec<Op>) -> Self {
        // Halve the memory when f32 loses nothing; one far value keeps the whole set in f64.
        let ops = if ops.iter().all(Op32::holds) {
            Ops::Single(ops.iter().map(Op32::narrow).collect())
        } else {
            Ops::Double(ops)
        };
        Self {
            kind,
            ops,
            at: (0.0, 0.0),
        }
    }

    /// The ops in order, each as an f64 `Op`.
    pub fn ops(&self) -> impl ExactSizeIterator<Item = Op> + Clone + '_ {
        match &self.ops {
            Ops::Single(ops) => Widen::Single(ops.iter()),
            Ops::Double(ops) => Widen::Double(ops.iter()),
        }
    }

    /// The ops from index `start` on, as `ops().skip(start)` yields them, without reading the
    /// ones before; empty past the end.
    pub fn ops_from(&self, start: usize) -> impl ExactSizeIterator<Item = Op> + Clone + '_ {
        match &self.ops {
            Ops::Single(ops) => Widen::Single(ops.get(start..).unwrap_or_default().iter()),
            Ops::Double(ops) => Widen::Double(ops.get(start..).unwrap_or_default().iter()),
        }
    }

    /// Bytes of the stored op values: the op count times 28 in single storage or 56 in
    /// double. Allocation slack beyond the count is not included.
    #[must_use]
    pub fn stored_bytes(&self) -> usize {
        match &self.ops {
            Ops::Single(ops) => std::mem::size_of_val(ops.as_slice()),
            Ops::Double(ops) => std::mem::size_of_val(ops.as_slice()),
        }
    }

    /// The world point this set's ops are local to, given the element's world origin.
    ///
    /// The sum stays in f64, so a set far from its element keeps full precision.
    #[must_use]
    pub fn origin_in(&self, element: (f64, f64)) -> (f64, f64) {
        (element.0 + self.at.0, element.1 + self.at.1)
    }
}

/// Laid-out text: its lines, the font size in world units, its face and the block's top-left
/// corner.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    /// The lines in order, already broken, capped and expanded for display. For a box label that
    /// does not fit its shape these are its rows, which can be more than the stored lines.
    pub lines: Vec<LabelLine>,
    /// Font size in world units.
    pub world_size: f32,
    /// The face the text is set in.
    pub family: FontFamily,
    /// Top-left corner of the text block, local to the element's origin.
    pub at: (f64, f64),
    /// How each line sits within the block's width.
    pub align: Align,
    /// The block's width as measured, in world units.
    width: f32,
    /// How far past `width` a fallback font is taken to paint a line, in world units, bounded
    /// whatever its length; 0 when the face covers every char.
    overhang: f32,
    /// The chars across `lines` that are not blank, counted once when the label is laid out.
    glyphs: usize,
    /// The chars inside the lines' lookalike ranges, counted once when the label is laid out.
    marks: usize,
}

impl Label {
    /// The text block's width in world units, as laid out.
    #[must_use]
    pub fn width(&self) -> f32 {
        self.width
    }

    /// The chars across the lines as laid out that are not [blank](crate::text::is_blank), tags'
    /// text included, so a frame can price the label without walking its text.
    #[must_use]
    pub fn glyphs(&self) -> usize {
        self.glyphs
    }

    /// The chars inside the lines' lookalike ranges, counted once when the label is laid out.
    #[must_use]
    pub fn marks(&self) -> usize {
        self.marks
    }
}

/// One label line as it is shown: hidden code points tagged, tabs as spaces.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct LabelLine {
    /// The display text: tags inlined, tabs as spaces.
    pub text: String,
    /// Byte ranges of `text` that are tags, ascending and disjoint.
    pub hidden: Vec<std::ops::Range<usize>>,
    /// Display byte ranges under a flagged word, ascending and disjoint; may cover tags and the
    /// cut mark.
    pub lookalike: Vec<std::ops::Range<usize>>,
    /// Whether this is a later row of the source line that the line before it shows.
    pub continues: bool,
}

/// An element's cached geometry: the hand-drawn sets, a plain outline for selection and
/// low detail, the label, and whether the box fallback replaced the rough output.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Geometry {
    /// The hand-drawn strokes and fills, in paint order.
    pub rough: Vec<OpSet>,
    /// The smooth outline of the same shape.
    pub outline: Vec<OpSet>,
    /// The element's text, if any.
    pub label: Option<Label>,
    /// True when generation failed or produced bad values and a plain box stands in.
    pub fallback: bool,
    /// A freedraw's centreline as one open Stroke set, which thin ink paints in place of its
    /// polygon; None for every other kind and for ink under two distinct points.
    pub spine: Option<OpSet>,
}

/// One element's cached geometry with the paint key it sorts by and the ids its ends follow.
#[derive(Debug, Clone)]
struct Entry {
    id: ElementId,
    z: ZKey,
    targets: Vec<ElementId>,
    built: rough::Built,
    /// Whether the source label or text, uncut, shows a hidden-character tag.
    hidden: bool,
    /// Whether a word of the source label or text, uncut, mixes lookalike scripts.
    lookalike: bool,
}

/// A board's cached geometry in paint order, culled by a flat bounds scan.
///
/// Edits reach it only through [`Scene::invalidate`] and [`Scene::invalidate_many`], which also
/// regenerate every arrow bound to a changed element.
#[derive(Debug, Clone, Default)]
pub struct Scene {
    entries: Vec<Entry>,
    index: BTreeMap<ElementId, usize>,
    arrows: BTreeMap<ElementId, BTreeSet<ElementId>>,
    generation: u64,
    /// How much every entry, fresh or rebuilt, is generated with.
    depth: rough::Depth,
}

/// Hands out scene generations; process-wide so a reloaded document never repeats one.
static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);

fn next_generation() -> u64 {
    NEXT_GENERATION.fetch_add(1, Ordering::Relaxed)
}

/// An element the view rectangle touches, as [`Scene::visible`] yields it.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Visible<'a> {
    /// The element's id.
    pub id: &'a ElementId,
    /// The element's position in the whole board's paint order.
    pub rank: u32,
    /// World bounds of everything the element paints.
    pub bounds: Rect,
    /// The world point the geometry's ops are local to.
    pub origin: (f64, f64),
    /// The cached geometry.
    pub geometry: &'a Geometry,
    /// What builds the fill lines `geometry` lacks, which paint under its rough sets; None when
    /// it lacks none, as always in a full scene.
    pub fill: Option<FillKey>,
}

/// A shape not yet on the board, built the way the scene builds a committed one.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct Draft {
    /// World bounds of everything the draft paints.
    pub bounds: Rect,
    /// The world point the geometry's ops are local to.
    pub origin: (f64, f64),
    /// The draft's geometry, identical to what the element gets once committed to a full scene.
    pub geometry: Geometry,
}

impl Draft {
    /// The draft as the scene shows a committed element: `id` at paint rank `rank`. Its `fill` is
    /// None, since a draft holds its own fill lines.
    #[must_use]
    pub fn visible<'a>(&'a self, id: &'a ElementId, rank: u32) -> Visible<'a> {
        Visible {
            id,
            rank,
            bounds: self.bounds,
            origin: self.origin,
            geometry: &self.geometry,
            fill: None,
        }
    }
}

impl From<rough::Built> for Draft {
    fn from(b: rough::Built) -> Self {
        Draft {
            bounds: b.bounds,
            origin: b.origin,
            geometry: b.geometry,
        }
    }
}

impl Scene {
    /// Builds `e`'s geometry without adding it to any scene, resolving bound arrow ends against
    /// `board` and laying out text with `m`.
    pub fn draft(e: &Element, board: &Board, m: &dyn TextMeasure) -> Draft {
        Draft::from(rough::build(e, board, m, rough::Depth::Full))
    }

    /// Drafts, in paint order, of each arrow not among `overrides` that is bound to one of
    /// them, with ends resolved against `overrides` before `board`. Empty past [`FOLLOW_MAX`].
    pub fn dependents(
        &self,
        board: &Board,
        overrides: &[Element],
        measure: &dyn TextMeasure,
    ) -> Vec<(ElementId, Draft)> {
        // Gather followers keyed by paint position, which dedups and orders them, and give up
        // as soon as the count passes the cap so a capped call costs only this scan.
        let overlay = rough::Overlay::new(board, overrides);
        let mut followers = BTreeMap::new();
        let linked = overrides
            .iter()
            .filter_map(|o| self.arrows.get(&o.id))
            .flatten();
        for arrow in linked.filter(|a| !overlay.overrides(a)) {
            if let Some(&at) = self.index.get(arrow) {
                followers.insert(at, arrow);
            }
            if followers.len() > FOLLOW_MAX {
                return Vec::new();
            }
        }
        // Mirror anchors on any override that normalises its board version's negative side,
        // as the committed resize will.
        let flips: Vec<_> = overrides
            .iter()
            .filter_map(|o| {
                let axes = anchor::flips(&board.get(&o.id)?.kind, &o.kind);
                (axes != (false, false)).then_some((&o.id, axes))
            })
            .collect();
        followers
            .into_values()
            .filter_map(|id| {
                let stored = board.get(id)?;
                let built = if flips.is_empty() {
                    rough::build(stored, &overlay, measure, self.depth)
                } else {
                    let mut arrow = stored.clone();
                    for &(target, axes) in &flips {
                        arrow = anchor::flipped(&arrow, target, axes);
                    }
                    rough::build(&arrow, &overlay, measure, self.depth)
                };
                Some((id.clone(), Draft::from(built)))
            })
            .collect()
    }

    /// The geometry's version: drawn from one process-wide counter by every build and every
    /// invalidation, so two scenes, or one scene before and after an edit, never share one.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The arrows with an end bound to `id`.
    pub fn bound_to(&self, id: &ElementId) -> impl Iterator<Item = &ElementId> {
        self.arrows.get(id).into_iter().flatten()
    }

    /// Generates every element of `board` in paint order, laying out text with `m`.
    pub fn build(board: &Board, m: &dyn TextMeasure) -> Scene {
        Scene::at_depth(board, m, rough::Depth::Full)
    }

    /// Generates every element of `board` like [`Scene::build`], without fill lines. Bounds,
    /// order and arrows are the full scene's, and every later edit keeps the fill lines out.
    pub fn outline(board: &Board, m: &dyn TextMeasure) -> Scene {
        Scene::at_depth(board, m, rough::Depth::Outline)
    }

    fn at_depth(board: &Board, m: &dyn TextMeasure, depth: rough::Depth) -> Scene {
        let mut scene = Scene {
            entries: board
                .paint_order()
                .map(|e| entry(e, board, m, depth))
                .collect(),
            generation: next_generation(),
            depth,
            ..Scene::default()
        };
        for e in &scene.entries {
            link(&mut scene.arrows, e);
        }
        scene.reindex();
        scene
    }

    /// Brings the cache in line with `board` after the element `id` was added, changed or
    /// removed, and regenerates every arrow bound to it.
    pub fn invalidate(&mut self, board: &Board, m: &dyn TextMeasure, id: &ElementId) {
        self.invalidate_many(board, m, &BTreeSet::from([id.clone()]));
    }

    /// Brings the cache in line with `board` after every id in `ids` was added, changed or
    /// removed, and regenerates each arrow bound to any of them once.
    pub fn invalidate_many(
        &mut self,
        board: &Board,
        m: &dyn TextMeasure,
        ids: &BTreeSet<ElementId>,
    ) {
        self.generation = next_generation();
        // One linear pass each: drop the stale entries, then merge the fresh ones, already in
        // paint order, into the survivors, so a select-all move never goes quadratic.
        let arrows = &mut self.arrows;
        self.entries.retain(|e| {
            let keep = !ids.contains(&e.id);
            if !keep {
                unlink(arrows, e);
            }
            keep
        });
        let mut fresh: Vec<Entry> = ids
            .iter()
            .filter_map(|id| board.get(id))
            .map(|e| entry(e, board, m, self.depth))
            .collect();
        fresh.sort_by(|a, b| (&a.z, &a.id).cmp(&(&b.z, &b.id)));
        for e in &fresh {
            link(&mut self.arrows, e);
        }
        let old = std::mem::take(&mut self.entries);
        let mut merged = Vec::with_capacity(old.len() + fresh.len());
        let (mut old, mut fresh) = (old.into_iter().peekable(), fresh.into_iter().peekable());
        loop {
            let take_old = match (old.peek(), fresh.peek()) {
                (Some(a), Some(b)) => (&a.z, &a.id) < (&b.z, &b.id),
                (Some(_), None) => true,
                (None, Some(_)) => false,
                (None, None) => break,
            };
            merged.extend(if take_old { old.next() } else { fresh.next() });
        }
        self.entries = merged;
        self.reindex();
        // Arrows that were members of the set were just built from the final board.
        let bound: BTreeSet<ElementId> = ids
            .iter()
            .filter_map(|id| self.arrows.get(id))
            .flatten()
            .filter(|arrow| !ids.contains(*arrow))
            .cloned()
            .collect();
        for arrow in bound {
            let (Some(e), Some(&i)) = (board.get(&arrow), self.index.get(&arrow)) else {
                continue;
            };
            if let Some(slot) = self.entries.get_mut(i) {
                slot.built = rough::build(e, board, m, self.depth);
            }
        }
    }

    /// Everything `v`'s element paints: the cached geometry, or a fresh full build where this
    /// is an outline scene that left the element's fill lines out. `v` must come from this
    /// scene, and `board` and `m` must be the ones it was built with.
    pub(crate) fn full<'a>(
        &self,
        v: &Visible<'a>,
        board: &Board,
        m: &dyn TextMeasure,
    ) -> Cow<'a, Geometry> {
        match board.get(v.id) {
            Some(e) if self.depth == rough::Depth::Outline && rough::has_fill_lines(e) => {
                Cow::Owned(rough::build(e, board, m, rough::Depth::Full).geometry)
            }
            _ => Cow::Borrowed(v.geometry),
        }
    }

    /// The union of every element's bounds, or `None` for an empty scene.
    pub fn bounds(&self) -> Option<Rect> {
        self.entries
            .iter()
            .map(|e| e.built.bounds)
            .reduce(|a, b| a.union(&b))
    }

    /// The elements whose bounds touch `view`, in paint order.
    pub fn visible(&self, view: Rect) -> impl Iterator<Item = Visible<'_>> {
        self.entries.iter().enumerate().filter_map(move |(i, e)| {
            if !e.built.bounds.intersects(&view) {
                return None;
            }
            Some(Visible {
                id: &e.id,
                rank: u32::try_from(i).ok()?,
                bounds: e.built.bounds,
                origin: e.built.origin,
                geometry: &e.built.geometry,
                fill: e.built.fill,
            })
        })
    }

    /// Like [`Scene::visible`], but every element `moved` accepts is shifted by `offset` world
    /// units before culling and reported at its shifted bounds and origin, and a label's
    /// element is kept a little past its bounds, where a fallback font may still paint ink.
    /// Paint order and ranks are unchanged.
    pub fn visible_moved<'a>(
        &'a self,
        view: Rect,
        offset: (f64, f64),
        moved: impl Fn(&ElementId) -> bool + 'a,
    ) -> impl Iterator<Item = Visible<'a>> {
        // Shift before the cull, so a shape dragged in from off screen is drawn where it lands.
        self.entries.iter().enumerate().filter_map(move |(i, e)| {
            let (dx, dy) = if moved(&e.id) { offset } else { (0.0, 0.0) };
            let b = e.built.bounds;
            let bounds = Rect::new(b.x0 + dx, b.y0 + dy, b.x1 + dx, b.y1 + dy);
            // The ink may pass either side, by the label's alignment; the bounds stay as they are.
            let label = e.built.geometry.label.as_ref();
            let past = label.map_or(0.0, |l| f64::from(l.overhang));
            let ink = Rect::new(bounds.x0 - past, bounds.y0, bounds.x1 + past, bounds.y1);
            if !ink.intersects(&view) {
                return None;
            }
            Some(Visible {
                id: &e.id,
                rank: u32::try_from(i).ok()?,
                bounds,
                origin: (e.built.origin.0 + dx, e.built.origin.1 + dy),
                geometry: &e.built.geometry,
                fill: e.built.fill,
            })
        })
    }

    /// The topmost element whose outline (or interior, when solid) lies within `margin_world`
    /// plus half its own stroke width of `at`; text hits on its bounds. A freedraw is solid ink
    /// whose polygon already is its painted edge, so its tolerance is `margin_world` alone.
    pub fn hit(&self, board: &Board, at: (f64, f64), margin_world: f64) -> Option<&ElementId> {
        // Top of paint order first; a cheap inflated-bounds check guards the outline walk.
        self.entries.iter().rev().find_map(|e| {
            let el = board.get(&e.id)?;
            let ink = matches!(el.kind, Kind::Freedraw(_));
            let tol = if ink {
                margin_world
            } else {
                margin_world + f64::from(el.stroke.width) / 20.0
            };
            let b = e.built.bounds;
            let near = Rect {
                x0: b.x0 - tol,
                y0: b.y0 - tol,
                x1: b.x1 + tol,
                y1: b.y1 + tol,
            };
            if !near.contains(at) {
                return None;
            }
            // The scene stores no fill, so solidity comes from the board element.
            let solid = e.built.geometry.fallback
                || match &el.kind {
                    Kind::Rect(x) | Kind::Ellipse(x) | Kind::Diamond(x) => {
                        !matches!(x.fill, Fill::None)
                    }
                    Kind::Freedraw(_) => true,
                    Kind::Line(_) | Kind::Arrow(_) | Kind::Text(_) => false,
                };
            let landed = matches!(el.kind, Kind::Text(_))
                || hit::touches(&e.built.geometry, e.built.origin, at, tol, solid);
            landed.then_some(&e.id)
        })
    }

    /// Elements whose bounds lie wholly inside `area`, in paint order.
    pub fn contained(&self, area: Rect) -> impl Iterator<Item = &ElementId> {
        self.entries
            .iter()
            .filter(move |e| {
                // Bounds are always ordered, so holding both corners holds the whole box.
                let b = e.built.bounds;
                area.contains((b.x0, b.y0)) && area.contains((b.x1, b.y1))
            })
            .map(|e| &e.id)
    }

    /// Elements whose label or text holds a code point the canvas shows as a `<U+...>` tag, in
    /// paint order. Box, arrow and free text labels count; the whole source is read, so a tag
    /// past the display cut of lines or chars still counts.
    pub fn hidden_labels(&self) -> impl Iterator<Item = &ElementId> {
        self.entries.iter().filter(|e| e.hidden).map(|e| &e.id)
    }

    /// Elements whose label or text has a word mixing lookalike scripts, as
    /// [`crate::text::lookalike_words`] judges it, in paint order; the whole source is read.
    pub fn lookalike_labels(&self) -> impl Iterator<Item = &ElementId> {
        self.entries.iter().filter(|e| e.lookalike).map(|e| &e.id)
    }

    /// The elements in [`Scene::hidden_labels`] or [`Scene::lookalike_labels`], each once, in
    /// paint order.
    pub fn findings(&self) -> impl Iterator<Item = &ElementId> {
        self.entries
            .iter()
            .filter(|e| e.hidden || e.lookalike)
            .map(|e| &e.id)
    }

    /// One element's world bounds.
    pub fn bounds_of(&self, id: &ElementId) -> Option<Rect> {
        let &i = self.index.get(id)?;
        self.entries.get(i).map(|e| e.built.bounds)
    }

    /// One element's place in the whole board's paint order, as [`Visible::rank`] gives it.
    #[must_use]
    pub fn rank(&self, id: &ElementId) -> Option<u32> {
        u32::try_from(*self.index.get(id)?).ok()
    }

    fn reindex(&mut self) {
        self.index = self
            .entries
            .iter()
            .enumerate()
            .map(|(i, e)| (e.id.clone(), i))
            .collect();
    }
}

/// Generates one element at `depth` and records the ids its arrow ends follow, if it is an
/// arrow.
fn entry(e: &Element, board: &Board, m: &dyn TextMeasure, depth: rough::Depth) -> Entry {
    let targets = if let Kind::Arrow(a) = &e.kind {
        [&a.from, &a.to]
            .into_iter()
            .filter_map(|end| match end {
                ArrowEnd::Bound { target, .. } => Some(target.clone()),
                ArrowEnd::Free(_) => None,
            })
            .collect()
    } else {
        Vec::new()
    };
    let source = match &e.kind {
        Kind::Rect(b) | Kind::Ellipse(b) | Kind::Diamond(b) => b.label.as_deref(),
        Kind::Arrow(a) => a.label.as_deref(),
        Kind::Text(t) => Some(t.content.as_str()),
        Kind::Line(_) | Kind::Freedraw(_) => None,
    };
    Entry {
        id: e.id.clone(),
        z: e.z.clone(),
        targets,
        built: rough::build(e, board, m, depth),
        hidden: source.is_some_and(label::shows_hidden),
        lookalike: source.is_some_and(|s| crate::text::lookalike_words(s).next().is_some()),
    }
}

/// Files an arrow under each element its ends follow.
fn link(arrows: &mut BTreeMap<ElementId, BTreeSet<ElementId>>, e: &Entry) {
    for t in &e.targets {
        arrows.entry(t.clone()).or_default().insert(e.id.clone());
    }
}

/// Removes an arrow from under its targets, dropping any target left with no arrows.
fn unlink(arrows: &mut BTreeMap<ElementId, BTreeSet<ElementId>>, e: &Entry) {
    for t in &e.targets {
        if let Some(set) = arrows.get_mut(t) {
            set.remove(&e.id);
            if set.is_empty() {
                arrows.remove(t);
            }
        }
    }
}

/// Lets a test plant sets no board yields, such as a spine with its own origin.
#[cfg(test)]
impl Scene {
    pub(crate) fn geometry_mut(&mut self, id: &ElementId) -> Option<&mut Geometry> {
        let i = *self.index.get(id)?;
        self.entries.get_mut(i).map(|e| &mut e.built.geometry)
    }
}

#[cfg(test)]
mod tests;
