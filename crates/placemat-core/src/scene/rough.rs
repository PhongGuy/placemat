//! Per-element hand-drawn geometry: roughr's output mapped into Placemat's op type, local to
//! the element's origin, with the hachure gap capped and a plain box standing in for any
//! generation that panics or produces a non-finite value.

mod coord;
mod fill;
mod hachure;

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};

use roughr::core::{
    Drawable, FillStyle as RoughFill, Op as RoughOp, OpSet as RoughOpSet, OpSetType, OpType,
    Options,
};
use roughr::generator::Generator;
use roughr::renderer;
use roughr::{Point2D, Srgba};

use self::coord::{Coord, Precision, local_extent};
pub use self::fill::FillKey;
use super::freehand::{self, SIZE_FACTOR, StrokeOptions};
use super::label::{in_shape, layout};
use super::style::drawn_tenths;
use super::{Geometry, Label, LabelLine, Op, OpSet, Rect, SetKind, TextMeasure};
use crate::board::{
    Arrow, ArrowEnd, Board, Boxed, Dash, Element, ElementId, Fill, FillStyle, Head, Kind,
    LABEL_FONT, Path, Seed, Text,
};

/// Where arrow ends find their targets: the board itself, or edits not yet committed to it.
pub(crate) trait Lookup {
    /// The element `id` names, if any.
    fn element(&self, id: &ElementId) -> Option<&Element>;
}

impl Lookup for Board {
    fn element(&self, id: &ElementId) -> Option<&Element> {
        self.get(id)
    }
}

/// A board seen through overrides: an overridden id answers with its override, any other with
/// the board's element. Borrows both, so a live drag never copies the board.
pub(crate) struct Overlay<'a> {
    overrides: BTreeMap<&'a ElementId, &'a Element>,
    board: &'a Board,
}

impl<'a> Overlay<'a> {
    /// `board` with each of `overrides` standing in for its namesake.
    pub(crate) fn new(board: &'a Board, overrides: &'a [Element]) -> Self {
        let overrides = overrides.iter().map(|e| (&e.id, e)).collect();
        Self { overrides, board }
    }

    /// Whether `id` is one of the overrides.
    pub(crate) fn overrides(&self, id: &ElementId) -> bool {
        self.overrides.contains_key(id)
    }
}

impl Lookup for Overlay<'_> {
    fn element(&self, id: &ElementId) -> Option<&Element> {
        match self.overrides.get(id) {
            Some(e) => Some(*e),
            None => self.board.get(id),
        }
    }
}

/// An element's geometry with the world origin its ops are local to and its world bounds.
#[derive(Debug, Clone)]
pub(crate) struct Built {
    pub(crate) origin: (f64, f64),
    pub(crate) bounds: Rect,
    pub(crate) geometry: Geometry,
    /// What builds the fill lines `geometry` lacks; None when it lacks none.
    pub(crate) fill: Option<FillKey>,
}

/// The most hachure lines a fill may hold across its extent.
pub(crate) const HACHURE_LINES_MAX: f32 = 2000.0;

/// The fill line gap: roughr's own default of four stroke widths with its 0.1 floor, widened
/// so a huge box never holds more than [`HACHURE_LINES_MAX`] lines.
pub(crate) fn hachure_gap(stroke_width: f32, extent: f32) -> f32 {
    (4.0 * stroke_width)
        .max(0.1)
        .max(extent / HACHURE_LINES_MAX)
}

/// How far a rough line bows from its chord, as a multiple of its offset: rough.js's default.
const BOWING: f32 = 1.0;
/// The most a rough line's points are displaced per unit of roughness, in world units: rough.js's
/// default. The bow of its control points also scales with the line's length.
const MAX_RANDOMNESS_OFFSET: f32 = 2.0;

/// Stored roughness below this keeps every vertex exact, as Excalidraw does.
const PRESERVE_VERTICES_BELOW: f32 = 2.0;
/// The smaller side a closed shape needs, in world units, before its jitter goes unscaled.
const FULL_ROUGHNESS_MIN_SIDE: f64 = 20.0;
/// The larger side any shape needs before its jitter goes unscaled.
const FULL_ROUGHNESS_MAX_SIDE: f64 = 50.0;
/// Below this larger side the jitter is cut to a third rather than a half.
const TINY_MAX_SIDE: f64 = 10.0;
/// The most a reduced roughness may be.
const REDUCED_ROUGHNESS_MAX: f32 = 2.5;

/// Excalidraw's size rule: unchanged when min >= 20 and max >= 50, or when `linear` and
/// max >= 50; otherwise roughness / (3 if max < 10 else 2), capped at 2.5. Sizes by magnitude.
pub(crate) fn adjusted_roughness(roughness: f32, w: f64, h: f64, linear: bool) -> f32 {
    let (w, h) = (w.abs(), h.abs());
    let (min, max) = (w.min(h), w.max(h));
    if max >= FULL_ROUGHNESS_MAX_SIDE && (linear || min >= FULL_ROUGHNESS_MIN_SIDE) {
        return roughness;
    }
    let divisor = if max < TINY_MAX_SIDE { 3.0 } else { 2.0 };
    (roughness / divisor).min(REDUCED_ROUGHNESS_MAX)
}

/// The jitter inputs shared by every roughr call for one element, in world units.
struct Style {
    seed: u64,
    width: f32,
    /// The width the outline paints at, wider than `width` for a dashed or dotted stroke.
    drawn: f32,
    roughness: f32,
    preserve_vertices: bool,
    /// Draw each rough line once: a second pass would set a dash's marks off their twins.
    one_pass: bool,
}

impl Style {
    /// The element's stored style: roughness unadjusted, vertices kept below
    /// [`PRESERVE_VERTICES_BELOW`], one pass for a dashed or dotted stroke as Excalidraw draws it.
    fn of(e: &Element) -> Style {
        let stroke = &e.stroke;
        Style {
            drawn: f32::from(drawn_tenths(stroke)) / 10.0,
            ..Style::stored(e.seed, stroke.width, stroke.roughness, stroke.dash)
        }
    }

    /// The style of a stroke `width` tenths wide and `roughness` tenths rough, `drawn` left at
    /// the stored width: generation never reads it, only the bounds do.
    fn stored(seed: Seed, width: u16, roughness: u16, dash: Dash) -> Style {
        let (width, roughness) = (f32::from(width) / 10.0, f32::from(roughness) / 10.0);
        Style {
            seed: u64::from(seed.get()),
            width,
            drawn: width,
            roughness,
            preserve_vertices: roughness < PRESERVE_VERTICES_BELOW,
            one_pass: dash != Dash::Solid,
        }
    }

    /// A copy with roughness adjusted for a `w` x `h` extent; the vertex flag stays the stored
    /// one. Call once, on the stored style.
    fn sized(&self, w: f64, h: f64, linear: bool) -> Style {
        Style {
            roughness: adjusted_roughness(self.roughness, w, h, linear),
            ..*self
        }
    }
}

/// How much of an element a build generates. Bounds never depend on it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Depth {
    /// Everything the element paints.
    #[default]
    Full,
    /// Everything but a line-filled box's fill lines.
    Outline,
}

/// Builds the element's geometry at `depth`; `board` resolves an arrow's bound ends and
/// `measure` lays out text and labels.
pub(crate) fn build(
    e: &Element,
    board: &dyn Lookup,
    measure: &dyn TextMeasure,
    depth: Depth,
) -> Built {
    let style = Style::of(e);
    let (origin, geometry, block) = match &e.kind {
        Kind::Rect(b) => boxed(b, Shape::Rect, &style, measure, depth),
        Kind::Ellipse(b) => boxed(b, Shape::Ellipse, &style, measure, depth),
        Kind::Diamond(b) => boxed(b, Shape::Diamond, &style, measure, depth),
        Kind::Line(p) => with_no_label(path(p, &style, |v, p| {
            // A line jitters by the span of its drawn vertices, the same at either precision.
            let (x0, y0, x1, y1) = vertex_box(v);
            let style = style.sized(x1 - x0, y1 - y0, true);
            match p {
                Precision::Single => polyline::<f32>(v, &style),
                Precision::Double => polyline::<f64>(v, &style),
            }
        })),
        Kind::Freedraw(p) => with_no_label(ink(p, &style)),
        Kind::Text(t) => return text(t, measure),
        Kind::Arrow(a) => arrow(a, e.stroke.width, board, &style, measure, |dx, dy, p| {
            // An arrow jitters by its painted span, after the tips pull in, at either precision.
            let style = style.sized(dx.abs(), dy.abs(), true);
            let (start, end) = (a.heads.start, a.heads.end);
            match p {
                Precision::Single => shaft(dx as f32, dy as f32, start, end, &style),
                Precision::Double => shaft(dx, dy, start, end, &style),
            }
        }),
    };
    // Ink fills its own outline; every other kind pads by the width its outline paints at.
    let pad = match e.kind {
        Kind::Freedraw(_) => style.width,
        Kind::Rect(_)
        | Kind::Ellipse(_)
        | Kind::Diamond(_)
        | Kind::Line(_)
        | Kind::Arrow(_)
        | Kind::Text(_) => style.drawn,
    };
    let bounds = bounds(origin, &geometry, pad, fill_margin(e), block);
    Built {
        origin,
        bounds,
        fill: left_out(e, &geometry, depth),
        geometry,
    }
}

/// The key of the fill lines a build of `e` at `depth` left out of `geometry`. A fallback box
/// stands in for the whole shape, so it left none out.
fn left_out(e: &Element, geometry: &Geometry, depth: Depth) -> Option<FillKey> {
    if depth == Depth::Full || geometry.fallback {
        return None;
    }
    FillKey::of(e)
}

/// The size share of the fill-line margin, per unit of the box's larger side: room for the
/// rounding of a fill cut in f32, and at any size for a zigzag's tilted rows, which bow past the
/// roughness term.
const FILL_SLACK: f64 = 1.0 / 8192.0;

/// [`FILL_SLACK`] for a hachure or cross-hatch cut in f64: room for the cut's own rounding.
/// Storing the lines in f32 needs next to none, as the outline they follow is held in f32 too.
const FILL_F64_SLACK: f64 = 1.0 / 4_294_967_296.0;

/// Whether a full build of `e` draws fill lines, which an outline build leaves out.
pub(crate) fn has_fill_lines(e: &Element) -> bool {
    FillKey::of(e).is_some()
}

/// The shape and box of a boxed `e`; None for every other kind.
pub(super) fn shape_of(e: &Element) -> Option<(Shape, &Boxed)> {
    match &e.kind {
        Kind::Rect(b) => Some((Shape::Rect, b)),
        Kind::Ellipse(b) => Some((Shape::Ellipse, b)),
        Kind::Diamond(b) => Some((Shape::Diamond, b)),
        Kind::Line(_) | Kind::Freedraw(_) | Kind::Arrow(_) | Kind::Text(_) => None,
    }
}

/// The shape and box `e` draws fill lines in and their style: one with a hachure, cross-hatch
/// or zigzag fill and neither side zero.
fn line_fill(e: &Element) -> Option<(Shape, &Boxed, FillStyle)> {
    let (shape, b) = shape_of(e)?;
    let Fill::Colour { style, .. } = b.fill else {
        return None;
    };
    let lines = matches!(
        style,
        FillStyle::Hachure | FillStyle::CrossHatch | FillStyle::Zigzag
    );
    (lines && b.size.w != 0 && b.size.h != 0).then_some((shape, b, style))
}

/// How far a line-filled box's fill lines may reach past its outline's op bound, beyond the
/// half-width every outline pads by: their points' displacement plus the size share. 0 for
/// anything else. A hachure line's bow scales with its chord, so the box's own room holds it.
fn fill_margin(e: &Element) -> f64 {
    let Some((_, b, style)) = line_fill(e) else {
        return 0.0;
    };
    let (w, h) = (f64::from(b.size.w).abs(), f64::from(b.size.h).abs());
    let r = adjusted_roughness(f32::from(e.stroke.roughness) / 10.0, w, h, false);
    let share = if fills_in_double(w, h) && style != FillStyle::Zigzag {
        FILL_F64_SLACK
    } else {
        FILL_SLACK
    };
    f64::from(MAX_RANDOMNESS_OFFSET) * f64::from(r) + w.max(h) * share
}

/// `generate` under `catch_unwind`, so a roughr bug costs one element its jitter rather than
/// the app; a panic gives the plain `w` x `h` box, and the result then passes [`checked`].
pub(crate) fn guarded(generate: impl FnOnce() -> Geometry, w: f64, h: f64) -> Geometry {
    match catch_unwind(AssertUnwindSafe(generate)) {
        Ok(g) => checked(g, w, h),
        Err(_) => plain_box(w, h, None),
    }
}

/// `g` when every op value and set origin is finite, else the plain `w` x `h` box marked as a
/// fallback.
pub(crate) fn checked(g: Geometry, w: f64, h: f64) -> Geometry {
    let mut sets = g.rough.iter().chain(&g.outline).chain(&g.spine);
    if sets.all(finite) {
        g
    } else {
        plain_box(w, h, g.label)
    }
}

/// Whether every op value of `s` and its origin are finite.
fn finite(s: &OpSet) -> bool {
    s.at.0.is_finite()
        && s.at.1.is_finite()
        && s.ops().all(|op| {
            points(op)
                .iter()
                .all(|(x, y)| x.is_finite() && y.is_finite())
        })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Shape {
    Rect,
    Ellipse,
    Diamond,
}

/// An element's world origin, its geometry, and the size of its label block (zero if none).
type Shaped = ((f64, f64), Geometry, (f32, f32));

fn with_no_label((origin, geometry): ((f64, f64), Geometry)) -> Shaped {
    (origin, geometry, (0.0, 0.0))
}

/// A free text: its measured block at its corner, with no ops; the bounds are the block.
fn text(t: &Text, measure: &dyn TextMeasure) -> Built {
    let origin = (f64::from(t.at.x), f64::from(t.at.y));
    let world_size = f32::from(t.font.size) / 10.0;
    let (lines, w, h) = layout(&t.content, world_size, t.font.family, measure);
    Built {
        origin,
        bounds: Rect::new(
            origin.0,
            origin.1,
            origin.0 + f64::from(w),
            origin.1 + f64::from(h),
        ),
        geometry: Geometry {
            label: Some(Label::new(
                lines,
                world_size,
                t.font.family,
                (0.0, 0.0),
                w,
                t.font.align,
            )),
            ..Geometry::default()
        },
        fill: None,
    }
}

/// A box or arrow label as it is stored, never wrapped: its lines and block size in
/// [`LABEL_FONT`].
fn label_layout(text: &str, measure: &dyn TextMeasure) -> (Vec<LabelLine>, f32, f32) {
    let world_size = f32::from(LABEL_FONT.size) / 10.0;
    layout(text, world_size, LABEL_FONT.family, measure)
}

/// The width and height of the block a box or arrow label lays out to as it is stored, in world
/// units: what a box must hold for the scene not to wrap its label.
pub fn label_size(text: &str, m: &dyn TextMeasure) -> (f32, f32) {
    let (_, w, h) = label_layout(text, m);
    (w, h)
}

/// A box or arrow label's `lines`, a block `w` x `h` in [`LABEL_FONT`], centred on `centre` with
/// its corner held at precision `p`, and the block's size.
fn centred(
    (lines, w, h): (Vec<LabelLine>, f32, f32),
    centre: (f64, f64),
    p: Precision,
) -> (Label, (f32, f32)) {
    let world_size = f32::from(LABEL_FONT.size) / 10.0;
    let at = (
        p.round(centre.0 - f64::from(w) / 2.0),
        p.round(centre.1 - f64::from(h) / 2.0),
    );
    let label = Label::new(
        lines,
        world_size,
        LABEL_FONT.family,
        at,
        w,
        LABEL_FONT.align,
    );
    (label, (w, h))
}

/// The label an element draws: an empty one is none.
fn shown(text: Option<&str>) -> Option<&str> {
    text.filter(|t| !t.is_empty())
}

fn labelled(mut g: Geometry, label: Option<(Label, (f32, f32))>) -> (Geometry, (f32, f32)) {
    match label {
        Some((label, block)) => {
            g.label = Some(label);
            (g, block)
        }
        None => (g, (0.0, 0.0)),
    }
}

/// A box drawn from its normalised corner: the full shape when both sides are positive, a
/// single unfilled line when one side is zero, and a dot when both are. A label is centred, and
/// broken into rows when it does not fit the shape.
fn boxed(
    b: &Boxed,
    shape: Shape,
    style: &Style,
    measure: &dyn TextMeasure,
    depth: Depth,
) -> Shaped {
    let (x, y) = (f64::from(b.at.x), f64::from(b.at.y));
    let (sw, sh) = (f64::from(b.size.w), f64::from(b.size.h));
    let origin = (x.min(x + sw), y.min(y + sh));
    let (w, h) = (sw.abs(), sh.abs());
    // Small boxes jitter less; the flat-box line and the fill share the sized style.
    let style = &style.sized(w, h, false);
    let fill = match b.fill {
        Fill::Colour { style, .. } => Some(style),
        Fill::None => None,
    };
    let p = Precision::of(local_extent([(w, h)], f64::from(style.width)));
    let geometry = match p {
        Precision::Single => box_geometry(shape, w as f32, h as f32, fill, style, depth),
        Precision::Double => box_geometry(shape, w, h, fill, style, depth),
    };
    let label = shown(b.label.as_deref()).map(|text| {
        let laid = in_shape(text, shape, (w, h), measure);
        let block = (laid.lines, laid.width, laid.height);
        centred(block, (w / 2.0, h / 2.0), p)
    });
    let (geometry, block) = labelled(geometry, label);
    (origin, geometry, block)
}

/// A `w` x `h` box's geometry generated in `F`: see [`boxed`].
fn box_geometry<F: Coord>(
    shape: Shape,
    w: F,
    h: F,
    fill: Option<FillStyle>,
    style: &Style,
    depth: Depth,
) -> Geometry {
    let zero = F::zero();
    let (wide, high): (f64, f64) = (w.into(), h.into());
    if w > zero && h > zero {
        let options = options(style, fill, wide.max(high) as f32);
        guarded(|| full_box(shape, w, h, options, depth), wide, high)
    } else if w > zero || h > zero {
        let options = options(style, None, 0.0);
        guarded(
            || Geometry {
                rough: sets(Generator::default().line(zero, zero, w, h, &Some(options))),
                outline: vec![stroke(vec![Op::Move(0.0, 0.0), Op::Line(wide, high)])],
                ..Geometry::default()
            },
            wide,
            high,
        )
    } else {
        dot((zero, zero), style.width)
    }
}

/// An arrow from its resolved start: `generate` draws the shaft and heads over the span (see
/// [`shaft`]) at the span's precision, a dot when both ends meet, and a label centred on the
/// shaft's midpoint. The span reaches `generate` already rounded to that precision.
fn arrow(
    a: &Arrow,
    width_tenths: u16,
    board: &dyn Lookup,
    style: &Style,
    measure: &dyn TextMeasure,
    generate: impl FnOnce(f64, f64, Precision) -> Geometry,
) -> Shaped {
    let (start, end) = tips(a, width_tenths, board, measure);
    let (dx, dy) = (end.0 - start.0, end.1 - start.1);
    let p = Precision::of(local_extent([(dx, dy)], f64::from(style.width)));
    let (dx, dy) = (p.round(dx), p.round(dy));
    let geometry = if dx == 0.0 && dy == 0.0 {
        dot::<f32>((0.0, 0.0), style.width)
    } else {
        // The fallback box spans both ends, so it is built at (0, 0) and moved there.
        let g = guarded(|| generate(dx, dy, p), dx.abs(), dy.abs());
        if g.fallback {
            shifted(g, dx.min(0.0), dy.min(0.0), p)
        } else {
            g
        }
    };
    let centre = (p.round(dx / 2.0), p.round(dy / 2.0));
    let label = shown(a.label.as_deref());
    let label = label.map(|text| centred(label_layout(text, measure), centre, p));
    let (geometry, block) = labelled(geometry, label);
    (start, geometry, block)
}

/// The shaft from (0, 0) to the span, one set per arrow or bar head and two per triangle or dot
/// head, its outline the plain shaft. The end head's sets are local to the span's end.
fn shaft<F: Coord>(dx: F, dy: F, start: Head, end: Head, style: &Style) -> Geometry {
    let zero = F::zero();
    let options = Some(options(style, None, 0.0));
    let mut rough = sets(Generator::default().line(zero, zero, dx, dy, &options));
    // Heads point along the shaft into their tip, sized by the stroke but never past half of it.
    let len = dx.hypot(dy);
    let (ux, uy) = (dx / len, dy / len);
    let size = F::of(f64::from((4.0 * style.width).max(10.0))).min(len / F::of(2.0));
    rough.extend(head(start, (zero, zero), (-ux, -uy), size, style));
    // The far head is drawn around (0, 0) and placed by its f64 origin, so its wings keep the
    // fine precision near zero instead of snapping to the coarse grid at the span's end.
    let (wide, high): (f64, f64) = (dx.into(), dy.into());
    let mut far = head(end, (zero, zero), (ux, uy), size, style);
    for set in &mut far {
        set.at = (wide, high);
    }
    rough.extend(far);
    Geometry {
        rough,
        outline: vec![stroke(vec![Op::Move(0.0, 0.0), Op::Line(wide, high)])],
        ..Geometry::default()
    }
}

/// One head at `tip`, pointing along the unit `dir`: its wings lie `size` back at 25 degrees
/// either side, a bar spans the same width across the tip, and a dot is a circle of that width
/// centred on it. A triangle or dot is a [`SetKind::Solid`] set and then its outline. Every
/// outline is [`SetKind::Undashed`], so a dashed arrow's head still draws solid.
fn head<F: Coord>(kind: Head, tip: (F, F), dir: (F, F), size: F, style: &Style) -> Vec<OpSet> {
    let mut sets = head_sets(kind, tip, dir, size, style);
    for set in sets.iter_mut().filter(|s| s.kind == SetKind::Stroke) {
        set.kind = SetKind::Undashed;
    }
    sets
}

/// The head's sets as roughr draws them, outlines still [`SetKind::Stroke`].
fn head_sets<F: Coord>(kind: Head, tip: (F, F), dir: (F, F), size: F, style: &Style) -> Vec<OpSet> {
    // The 25-degree turn stays the f32 constant every head has used, met in `F`.
    let (sin, cos) = 25f32.to_radians().sin_cos();
    let (sin, cos) = (F::of(f64::from(sin)), F::of(f64::from(cos)));
    let wing = |s: F| {
        let (rx, ry) = (dir.0 * cos - s * dir.1 * sin, s * dir.0 * sin + dir.1 * cos);
        Point2D::new(tip.0 - size * rx, tip.1 - size * ry)
    };
    let (left, right, point) = (wing(F::one()), wing(-F::one()), Point2D::new(tip.0, tip.1));
    let generator = Generator::default();
    let options = Some(line_head(style));
    match kind {
        Head::None => Vec::new(),
        Head::Arrow => sets(generator.linear_path(&[left, point, right], false, &options)),
        Head::Triangle => {
            let options = Some(filled_head(style, 1.0, true));
            solid_then_outline(generator.polygon(&[point, left, right], &options))
        }
        Head::Bar => {
            let (nx, ny) = (-dir.1 * size * sin, dir.0 * size * sin);
            sets(generator.line(tip.0 - nx, tip.1 - ny, tip.0 + nx, tip.1 + ny, &options))
        }
        Head::Dot => {
            let d = F::of(2.0) * size * sin;
            let options = Some(filled_head(style, 0.5, false));
            solid_then_outline(generator.ellipse(tip.0, tip.1, d, d, &options))
        }
    }
}

/// An open or bar head's options, as Excalidraw draws them: the shaft's options with the jitter
/// capped at 1, so a rough arrow still ends in a clean head.
fn line_head(style: &Style) -> Options {
    let mut options = options(style, None, 0.0);
    options.roughness = Some(style.roughness.min(1.0));
    options
}

/// A filled head's outline options, as Excalidraw draws them: one pass, the jitter capped so
/// the fill reads as a shape, and a triangle's corners kept on its tip and wings.
fn filled_head(style: &Style, roughness_cap: f32, preserve_vertices: bool) -> Options {
    let mut options = options(style, None, 0.0);
    options.roughness = Some(style.roughness.min(roughness_cap));
    options.disable_multi_stroke = Some(true);
    options.preserve_vertices = Some(preserve_vertices);
    options
}

/// The outline's own path, its subpaths joined into one closed region, painted before it. Built
/// from the outline rather than roughr's fill so the two match and no random draws are added.
fn solid_then_outline<F: Coord>(d: Drawable<F>) -> Vec<OpSet> {
    let outline = sets(d);
    let solid = outline.iter().flat_map(OpSet::ops).enumerate();
    let solid = solid.map(|(i, op)| match op {
        Op::Move(x, y) if i > 0 => Op::Line(x, y),
        Op::Move(..) | Op::Line(..) | Op::Cubic(_) => op,
    });
    let solid = OpSet::new(SetKind::Solid, solid.collect());
    std::iter::once(solid).chain(outline).collect()
}

/// The arrow's start and end as painted: each end resolved, and an attached end moved
/// `4 + width / 20` world units inward, `width` being the stroke width in tenths.
pub(crate) fn tips(
    a: &Arrow,
    width: u16,
    board: &dyn Lookup,
    m: &dyn TextMeasure,
) -> ((f64, f64), (f64, f64)) {
    let (mut start, from_attached) = resolved(&a.from, board, m);
    let (mut end, to_attached) = resolved(&a.to, board, m);
    // A shaft no longer than both gaps keeps its anchors, so it never turns round or vanishes.
    let g = 4.0 + f64::from(width) / 20.0;
    let (dx, dy) = (end.0 - start.0, end.1 - start.1);
    let len = dx.hypot(dy);
    if len > 2.0 * g {
        let (ux, uy) = (dx / len, dy / len);
        if from_attached {
            start = (start.0 + ux * g, start.1 + uy * g);
        }
        if to_attached {
            end = (end.0 - ux * g, end.1 - uy * g);
        }
    }
    (start, end)
}

/// An end's world point, and whether it is bound to a target that resolves.
fn resolved(end: &ArrowEnd, board: &dyn Lookup, m: &dyn TextMeasure) -> ((f64, f64), bool) {
    match end {
        ArrowEnd::Free(p) => ((f64::from(p.x), f64::from(p.y)), false),
        ArrowEnd::Bound { target, anchor } => {
            let Some((x, y, w, h)) = board.element(target).and_then(|t| nominal(&t.kind, m)) else {
                return ((0.0, 0.0), false);
            };
            let along = |f: u16| f64::from(f) / 10_000.0;
            ((x + w * along(anchor.x), y + h * along(anchor.y)), true)
        }
    }
}

/// Where an arrow end sits in the world: a free end's point, or the anchor fraction of the
/// target's nominal box; an arrow or missing target gives the board origin, as repair does.
pub(crate) fn resolve(end: &ArrowEnd, board: &dyn Lookup, measure: &dyn TextMeasure) -> (f64, f64) {
    resolved(end, board, measure).0
}

/// An arrow target's box as corner and size: a box as written, a text's measured block, a
/// path's vertex bounds; an arrow has none.
pub(crate) fn nominal(kind: &Kind, measure: &dyn TextMeasure) -> Option<(f64, f64, f64, f64)> {
    match kind {
        Kind::Rect(b) | Kind::Ellipse(b) | Kind::Diamond(b) => Some((
            f64::from(b.at.x),
            f64::from(b.at.y),
            f64::from(b.size.w),
            f64::from(b.size.h),
        )),
        Kind::Text(t) => {
            let (_, w, h) = layout(
                &t.content,
                f32::from(t.font.size) / 10.0,
                t.font.family,
                measure,
            );
            Some((
                f64::from(t.at.x),
                f64::from(t.at.y),
                f64::from(w),
                f64::from(h),
            ))
        }
        Kind::Line(p) | Kind::Freedraw(p) => {
            let (x0, y0, x1, y1) = p.points.iter().fold(
                (i32::MAX, i32::MAX, i32::MIN, i32::MIN),
                |(a, b, c, d), q| (a.min(q.x), b.min(q.y), c.max(q.x), d.max(q.y)),
            );
            let (ax, ay) = (f64::from(p.at.x), f64::from(p.at.y));
            if x0 > x1 {
                return Some((ax, ay, 0.0, 0.0));
            }
            let tenth = |v: i32| f64::from(v) / 10.0;
            Some((
                ax + tenth(x0),
                ay + tenth(y0),
                tenth(x1) - tenth(x0),
                tenth(y1) - tenth(y0),
            ))
        }
        Kind::Arrow(_) => None,
    }
}

/// A full `w` x `h` box generated in `F`: roughr's shape, or its outline around the ported
/// hachure fill (left out at [`Depth::Outline`]), and the plain outline.
fn full_box<F: Coord>(shape: Shape, w: F, h: F, options: Options, depth: Depth) -> Geometry {
    let (zero, two) = (F::zero(), F::of(2.0));
    let diamond = diamond(w, h);
    let line_fill = matches!(
        options.fill_style,
        Some(RoughFill::Hachure | RoughFill::CrossHatch | RoughFill::ZigZag)
    );
    let rough = if line_fill && options.fill.is_some() {
        line_filled(shape, w, h, &diamond, options, depth)
    } else {
        let generator = Generator::default();
        let options = Some(options);
        sets(match shape {
            Shape::Rect => generator.rectangle(zero, zero, w, h, &options),
            Shape::Ellipse => generator.ellipse(w / two, h / two, w, h, &options),
            Shape::Diamond => generator.polygon(&diamond, &options),
        })
    };
    let outline = match shape {
        Shape::Rect => rect_ops(w.into(), h.into()),
        Shape::Ellipse => ellipse_ops((w / two, h / two), w / two, h / two),
        Shape::Diamond => {
            let mid: f64 = (w / two).into();
            let mut ops = vec![Op::Move(mid, 0.0)];
            ops.extend(
                diamond
                    .iter()
                    .skip(1)
                    .map(|p| Op::Line(p.x.into(), p.y.into())),
            );
            ops.push(Op::Line(mid, 0.0));
            ops
        }
    };
    Geometry {
        rough,
        outline: vec![stroke(outline)],
        ..Geometry::default()
    }
}

/// The corners of the diamond in a `w` x `h` box, clockwise from the top.
fn diamond<F: Coord>(w: F, h: F) -> [Point2D<F>; 4] {
    let (zero, two) = (F::zero(), F::of(2.0));
    [
        Point2D::new(w / two, zero),
        Point2D::new(w, h / two),
        Point2D::new(w / two, h),
        Point2D::new(zero, h / two),
    ]
}

/// The largest box side whose fill lines are cut in f32. Past it, rounding while the lines are
/// rotated and walked carries them visibly out of the outline.
const FILL_SINGLE_MAX: f64 = 4096.0;

/// Whether a `w` x `h` box's fill lines are cut in f64, whatever float its outline is drawn in.
fn fills_in_double(w: f64, h: f64) -> bool {
    w.max(h) > FILL_SINGLE_MAX
}

/// A line-filled box in the generator's set order, fill then outline. The outline is drawn first
/// on the one random stream, as the generator does, so it matches the generator's exactly and
/// only the fill, cut by [`hachure::fill`], differs. At [`Depth::Outline`] the fill is skipped.
fn line_filled<F: Coord>(
    shape: Shape,
    w: F,
    h: F,
    diamond: &[Point2D<F>],
    mut o: Options,
    depth: Depth,
) -> Vec<OpSet> {
    let (outline, polygon) = outlined(shape, w, h, diamond, &mut o);
    let stroked = o.stroke.is_some().then_some(outline);
    if depth == Depth::Outline {
        return op_sets(stroked);
    }
    let mut sets = vec![fill_set(w, h, &polygon, &mut o)];
    sets.extend(op_sets(stroked));
    sets
}

/// The rough outline of a line-filled box and the polygon its fill is cut from. It advances the
/// random stream in `o`, which [`fill_set`] must then carry on from.
fn outlined<F: Coord>(
    shape: Shape,
    w: F,
    h: F,
    diamond: &[Point2D<F>],
    o: &mut Options,
) -> (RoughOpSet<F>, Vec<Point2D<F>>) {
    let (zero, two) = (F::zero(), F::of(2.0));
    match shape {
        Shape::Rect => {
            let corners = [(zero, zero), (w, zero), (w, h), (zero, h)];
            let polygon = corners.iter().map(|&(x, y)| Point2D::new(x, y)).collect();
            (renderer::rectangle(zero, zero, w, h, o), polygon)
        }
        Shape::Ellipse => {
            let params = renderer::generate_ellipse_params(w, h, o);
            let drawn = renderer::ellipse_with_params(w / two, h / two, o, &params);
            (drawn.opset, drawn.estimated_points)
        }
        Shape::Diamond => (renderer::polygon(diamond, o), diamond.to_vec()),
    }
}

/// The fill lines of a `w` x `h` box cut from `polygon`, on the options its outline was drawn
/// with. A fill cut in f64 is rounded back to `F`, so it is stored no wider than its outline.
fn fill_set<F: Coord>(w: F, h: F, polygon: &[Point2D<F>], o: &mut Options) -> OpSet {
    if fills_in_double(w.into(), h.into()) {
        let wide: Vec<Point2D<f64>> = polygon
            .iter()
            .map(|p| Point2D::new(p.x.into(), p.y.into()))
            .collect();
        op_set(&hachure::fill(&wide, o), |v| F::of(v).into())
    } else {
        op_set(&hachure::fill(polygon, o), |v| v)
    }
}

/// The path's world origin, its precision, and its vertices in world units local to it,
/// consecutive repeats dropped and each rounded by that precision.
fn vertices(p: &Path, stroke_width: f32) -> ((f64, f64), Precision, Vec<(f64, f64)>) {
    let origin = (f64::from(p.at.x), f64::from(p.at.y));
    let mut points = p.points.clone();
    points.dedup();
    let tenth = |v: i32| f64::from(v) / 10.0;
    let exact: Vec<(f64, f64)> = points.iter().map(|q| (tenth(q.x), tenth(q.y))).collect();
    let precision = Precision::of(local_extent(exact.iter().copied(), f64::from(stroke_width)));
    let round = |(x, y): (f64, f64)| (precision.round(x), precision.round(y));
    (origin, precision, exact.into_iter().map(round).collect())
}

/// The box around `vertices` as `(x0, y0, x1, y1)`, inverted (infinite) when there are none.
fn vertex_box(vertices: &[(f64, f64)]) -> (f64, f64, f64, f64) {
    vertices.iter().fold(
        (
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ),
        |(a, b, c, d), &(x, y)| (a.min(x), b.min(y), c.max(x), d.max(y)),
    )
}

/// `generate` over `vertices` at precision `p` under [`guarded`]; the fallback box is the
/// vertex AABB, so it is built at (0, 0) and moved there.
fn guarded_over(
    vertices: &[(f64, f64)],
    p: Precision,
    generate: impl FnOnce(&[(f64, f64)], Precision) -> Geometry,
) -> Geometry {
    let (x0, y0, x1, y1) = vertex_box(vertices);
    let g = guarded(|| generate(vertices, p), p.round(x1 - x0), p.round(y1 - y0));
    if g.fallback { shifted(g, x0, y0, p) } else { g }
}

/// A path from its origin: tenths become world units and consecutive repeats are dropped.
/// Under two vertices it is a dot; otherwise `generate` draws the vertices at the path's
/// precision (see [`polyline`]).
fn path(
    p: &Path,
    style: &Style,
    generate: impl FnOnce(&[(f64, f64)], Precision) -> Geometry,
) -> ((f64, f64), Geometry) {
    let (origin, precision, vertices) = vertices(p, style.width);
    let geometry = match (vertices.as_slice(), precision) {
        ([], _) => dot::<f32>((0.0, 0.0), style.width),
        ([(x, y)], Precision::Single) => dot((*x as f32, *y as f32), style.width),
        ([only], Precision::Double) => dot(*only, style.width),
        _ => guarded_over(&vertices, precision, generate),
    };
    (origin, geometry)
}

/// A freedraw as perfect-freehand ink: one closed polygon, painted and outlined alike, as wide
/// as the stroke times [`SIZE_FACTOR`], plus its spine over two or more distinct points. No
/// points inks a dot at the origin. The polygon is held at the path's precision.
fn ink(p: &Path, style: &Style) -> ((f64, f64), Geometry) {
    let (origin, precision, mut vertices) = vertices(p, style.width);
    if vertices.is_empty() {
        vertices.push((0.0, 0.0));
    }
    let options = StrokeOptions {
        size: style.width.max(0.1) * SIZE_FACTOR,
        thinning: 0.0,
        smoothing: 0.5,
        streamline: 0.0,
        last: true,
    };
    let geometry = guarded_over(&vertices, precision, |v, p| {
        // Sparse sharp corners get a point first so their sides keep the full width.
        let cornered = freehand::corner_points(v, f64::from(options.size));
        let polygon: Vec<(f64, f64)> = freehand::outline_for(&cornered, &options, v.len())
            .into_iter()
            .map(|(x, y)| (p.round(x), p.round(y)))
            .collect();
        let set = OpSet::new(SetKind::Ink, traced(&polygon));
        // Thin ink strokes its centreline instead, so keep it beside the polygon.
        let spine = (v.len() >= 2).then(|| stroke(traced(v)));
        Geometry {
            rough: vec![set.clone()],
            outline: vec![set],
            spine,
            ..Geometry::default()
        }
    });
    (origin, geometry)
}

/// A line as roughr's linear path generated in `F`; the outline is the vertices.
fn polyline<F: Coord>(vertices: &[(f64, f64)], style: &Style) -> Geometry {
    let generator = Generator::default();
    let points: Vec<Point2D<F>> = vertices
        .iter()
        .map(|&(x, y)| Point2D::new(F::of(x), F::of(y)))
        .collect();
    let options = options(style, None, 0.0);
    let rough = generator.linear_path(&points, false, &Some(options));
    Geometry {
        rough: sets(rough),
        outline: vec![stroke(traced(vertices))],
        ..Geometry::default()
    }
}

/// `vertices` as one subpath: a move to the first, then lines through the rest.
fn traced(vertices: &[(f64, f64)]) -> Vec<Op> {
    let mut ops = Vec::with_capacity(vertices.len());
    for (i, &(x, y)) in vertices.iter().enumerate() {
        ops.push(if i == 0 {
            Op::Move(x, y)
        } else {
            Op::Line(x, y)
        });
    }
    ops
}

/// roughr options for one call: the element's jitter bowed as rough.js bows it, a dummy colour
/// (paint applies the element's own), and the capped hachure gap on a filled shape only.
fn options(style: &Style, fill: Option<FillStyle>, extent: f32) -> Options {
    let mut options = Options {
        seed: Some(style.seed),
        stroke_width: Some(style.width),
        roughness: Some(style.roughness),
        preserve_vertices: Some(style.preserve_vertices),
        disable_multi_stroke: Some(style.one_pass),
        bowing: Some(BOWING),
        max_randomness_offset: Some(MAX_RANDOMNESS_OFFSET),
        ..Options::default()
    };
    if let Some(fill) = fill {
        options.fill = Some(Srgba::new(0.0, 0.0, 0.0, 1.0));
        options.fill_style = Some(match fill {
            FillStyle::Hachure => RoughFill::Hachure,
            FillStyle::CrossHatch => RoughFill::CrossHatch,
            FillStyle::Solid => RoughFill::Solid,
            FillStyle::Zigzag => RoughFill::ZigZag,
        });
        options.hachure_gap = Some(hachure_gap(style.width, extent));
    }
    options
}

fn sets<F: Coord>(d: Drawable<F>) -> Vec<OpSet> {
    op_sets(d.sets)
}

fn op_sets<F: Coord>(sets: impl IntoIterator<Item = RoughOpSet<F>>) -> Vec<OpSet> {
    sets.into_iter().map(|s| op_set(&s, |v| v)).collect()
}

/// One roughr set as an [`OpSet`], every value passed through `held`.
fn op_set<F: Coord>(s: &RoughOpSet<F>, held: impl Fn(f64) -> f64) -> OpSet {
    let kind = match s.op_set_type {
        OpSetType::Path => SetKind::Stroke,
        OpSetType::FillPath => SetKind::Fill,
        OpSetType::FillSketch => SetKind::Sketch,
    };
    let ops = s.ops.iter().map(|o| match op(o) {
        Op::Move(x, y) => Op::Move(held(x), held(y)),
        Op::Line(x, y) => Op::Line(held(x), held(y)),
        Op::Cubic(c) => Op::Cubic(c.map(&held)),
    });
    OpSet::new(kind, ops.collect())
}

/// One roughr op by its data's shape; a malformed one becomes NaN so [`checked`] rejects it.
fn op<F: Coord>(o: &RoughOp<F>) -> Op {
    match (&o.op, o.data.as_slice()) {
        (OpType::Move, &[x, y]) => Op::Move(x.into(), y.into()),
        (OpType::LineTo, &[x, y]) => Op::Line(x.into(), y.into()),
        (OpType::BCurveTo, &[a, b, c, d, e, f]) => Op::Cubic([a, b, c, d, e, f].map(Into::into)),
        _ => Op::Move(f64::NAN, f64::NAN),
    }
}

fn stroke(ops: Vec<Op>) -> OpSet {
    OpSet::new(SetKind::Stroke, ops)
}

/// The closed `w` x `h` box from (0, 0), clockwise.
fn rect_ops(w: f64, h: f64) -> Vec<Op> {
    vec![
        Op::Move(0.0, 0.0),
        Op::Line(w, 0.0),
        Op::Line(w, h),
        Op::Line(0.0, h),
        Op::Line(0.0, 0.0),
    ]
}

/// An ellipse as four quarter-arc cubics, starting at its rightmost point.
fn ellipse_ops<F: Coord>((cx, cy): (F, F), rx: F, ry: F) -> Vec<Op> {
    // The quarter-arc constant stays the f32 value it has always been, whatever `F` is.
    let k = F::of(f64::from(0.552_284_8_f32));
    let (kx, ky) = (k * rx, k * ry);
    vec![
        Op::Move((cx + rx).into(), cy.into()),
        Op::Cubic([cx + rx, cy + ky, cx + kx, cy + ry, cx, cy + ry].map(Into::into)),
        Op::Cubic([cx - kx, cy + ry, cx - rx, cy + ky, cx - rx, cy].map(Into::into)),
        Op::Cubic([cx - rx, cy - ky, cx - kx, cy - ry, cx, cy - ry].map(Into::into)),
        Op::Cubic([cx + kx, cy - ry, cx + rx, cy - ky, cx + rx, cy].map(Into::into)),
    ]
}

/// A plain round dot at `centre`, the same set drawn rough and as the outline.
fn dot<F: Coord>(centre: (F, F), stroke_width: f32) -> Geometry {
    let r = F::of(f64::from(stroke_width.max(1.0) / 4.0));
    let set = stroke(ellipse_ops(centre, r, r));
    Geometry {
        rough: vec![set.clone()],
        outline: vec![set],
        ..Geometry::default()
    }
}

fn plain_box(w: f64, h: f64, label: Option<super::Label>) -> Geometry {
    let set = stroke(rect_ops(w, h));
    Geometry {
        rough: vec![set.clone()],
        outline: vec![set],
        label,
        fallback: true,
        spine: None,
    }
}

/// The coordinate pairs an op touches, control points included.
fn points(op: Op) -> Vec<(f64, f64)> {
    match op {
        Op::Move(x, y) | Op::Line(x, y) => vec![(x, y)],
        Op::Cubic([a, b, c, d, e, f]) => vec![(a, b), (c, d), (e, f)],
    }
}

fn shifted(mut g: Geometry, dx: f64, dy: f64, p: Precision) -> Geometry {
    // Each sum is held at the element's precision, so a Single fallback box keeps f32 values.
    let by = |v: f64, d: f64| p.round(v + d);
    // Each set is rebuilt from its moved ops, keeping its kind and its own origin.
    for set in g.rough.iter_mut().chain(&mut g.outline) {
        let moved = set.ops().map(|op| match op {
            Op::Move(x, y) => Op::Move(by(x, dx), by(y, dy)),
            Op::Line(x, y) => Op::Line(by(x, dx), by(y, dy)),
            Op::Cubic([a, b, c, d, e, f]) => Op::Cubic([
                by(a, dx),
                by(b, dy),
                by(c, dx),
                by(d, dy),
                by(e, dx),
                by(f, dy),
            ]),
        });
        let at = set.at;
        *set = OpSet::new(set.kind, moved.collect());
        set.at = at;
    }
    g
}

/// The world AABB of every op coordinate outside the fill sketch, padded by half the stroke
/// width plus `widen`, unioned with the label's `block`.
fn bounds(
    origin: (f64, f64),
    g: &Geometry,
    stroke_width: f32,
    widen: f64,
    block: (f32, f32),
) -> Rect {
    let label = g.label.as_ref().map(|l| {
        let (x, y) = (origin.0 + l.at.0, origin.1 + l.at.1);
        Rect::new(x, y, x + f64::from(block.0), y + f64::from(block.1))
    });
    let ops = ops_bounds(origin, g, stroke_width, widen);
    match (ops, label) {
        (Some(a), Some(b)) => a.union(&b),
        (Some(r), None) | (None, Some(r)) => r,
        (None, None) => Rect::new(origin.0, origin.1, origin.0, origin.1),
    }
}

fn ops_bounds(origin: (f64, f64), g: &Geometry, stroke_width: f32, widen: f64) -> Option<Rect> {
    // Each set's points are local to its own origin, so place them in world space before folding.
    // Fill lines are left out: `widen` stands in for them, so a build without them bounds the same.
    let sets = g.rough.iter().chain(&g.outline);
    let all = sets.filter(|s| s.kind != SetKind::Sketch).flat_map(|s| {
        let o = s.origin_in(origin);
        s.ops()
            .flat_map(points)
            .map(move |(x, y)| (o.0 + x, o.1 + y))
    });
    let (x0, y0, x1, y1) = all.fold(
        (
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ),
        |(a, b, c, d), (x, y)| (a.min(x), b.min(y), c.max(x), d.max(y)),
    );
    if x0 > x1 {
        return None;
    }
    let pad = f64::from(stroke_width) / 2.0 + widen;
    Some(Rect::new(x0 - pad, y0 - pad, x1 + pad, y1 + pad))
}

#[cfg(test)]
mod tests;
