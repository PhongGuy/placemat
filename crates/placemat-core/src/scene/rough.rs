//! Per-element hand-drawn geometry: roughr's output mapped into Placemat's op type, local to
//! the element's origin, with the hachure gap capped and a plain box standing in for any
//! generation that panics or produces a non-finite value.

mod coord;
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

use super::freehand::{self, SIZE_FACTOR, StrokeOptions};
use super::label::layout;
use super::{Geometry, Label, Op, OpSet, Rect, SetKind, TextMeasure};
use crate::board::{
    Arrow, ArrowEnd, Board, Boxed, Element, ElementId, Fill, FillStyle, Head, Kind, LABEL_FONT,
    Path, Text,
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

/// The jitter inputs shared by every roughr call for one element, in world units.
struct Style {
    seed: u64,
    width: f32,
    roughness: f32,
}

/// Builds the element's geometry; `board` resolves an arrow's bound ends and `measure` lays
/// out text and labels.
pub(crate) fn build(e: &Element, board: &dyn Lookup, measure: &dyn TextMeasure) -> Built {
    let style = Style {
        seed: u64::from(e.seed.get()),
        width: f32::from(e.stroke.width) / 10.0,
        roughness: f32::from(e.stroke.roughness) / 10.0,
    };
    let (origin, geometry, block) = match &e.kind {
        Kind::Rect(b) => boxed(b, Shape::Rect, &style, measure),
        Kind::Ellipse(b) => boxed(b, Shape::Ellipse, &style, measure),
        Kind::Diamond(b) => boxed(b, Shape::Diamond, &style, measure),
        Kind::Line(p) => with_no_label(path(p, &style, |v| polyline(v, &style))),
        Kind::Freedraw(p) => with_no_label(ink(p, &style)),
        Kind::Text(t) => return text(t, measure),
        Kind::Arrow(a) => arrow(a, e.stroke.width, board, &style, measure, |dx, dy| {
            shaft(dx, dy, a.heads.start, a.heads.end, &style)
        }),
    };
    let bounds = bounds(origin, &geometry, style.width, block);
    Built {
        origin,
        bounds,
        geometry,
    }
}

/// `generate` under `catch_unwind`, so a roughr bug costs one element its jitter rather than
/// the app; a panic gives the plain `w` x `h` box, and the result then passes [`checked`].
pub(crate) fn guarded(generate: impl FnOnce() -> Geometry, w: f32, h: f32) -> Geometry {
    match catch_unwind(AssertUnwindSafe(generate)) {
        Ok(g) => checked(g, w, h),
        Err(_) => plain_box(w, h, None),
    }
}

/// `g` when every op value and set origin is finite, else the plain `w` x `h` box marked as a
/// fallback.
pub(crate) fn checked(g: Geometry, w: f32, h: f32) -> Geometry {
    let finite = g.rough.iter().chain(&g.outline).chain(&g.spine).all(|s| {
        s.at.0.is_finite()
            && s.at.1.is_finite()
            && s.ops.iter().all(|op| {
                points(op)
                    .iter()
                    .all(|(x, y)| x.is_finite() && y.is_finite())
            })
    });
    if finite { g } else { plain_box(w, h, g.label) }
}

#[derive(Clone, Copy)]
enum Shape {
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
            label: Some(Label {
                lines,
                world_size,
                family: t.font.family,
                at: (0.0, 0.0),
                align: t.font.align,
            }),
            ..Geometry::default()
        },
    }
}

/// A box or arrow label laid out in [`LABEL_FONT`] and centred on `centre`, with its block
/// size; an absent or empty label is no label.
fn centred(
    text: Option<&str>,
    centre: (f32, f32),
    measure: &dyn TextMeasure,
) -> Option<(Label, (f32, f32))> {
    let text = text.filter(|t| !t.is_empty())?;
    let world_size = f32::from(LABEL_FONT.size) / 10.0;
    let (lines, w, h) = layout(text, world_size, LABEL_FONT.family, measure);
    let label = Label {
        lines,
        world_size,
        family: LABEL_FONT.family,
        at: (f64::from(centre.0 - w / 2.0), f64::from(centre.1 - h / 2.0)),
        align: LABEL_FONT.align,
    };
    Some((label, (w, h)))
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
/// single unfilled line when one side is zero, and a dot when both are. A label is centred.
fn boxed(b: &Boxed, shape: Shape, style: &Style, measure: &dyn TextMeasure) -> Shaped {
    let (x, y) = (f64::from(b.at.x), f64::from(b.at.y));
    let (sw, sh) = (f64::from(b.size.w), f64::from(b.size.h));
    let origin = (x.min(x + sw), y.min(y + sh));
    let (w, h) = (sw.abs() as f32, sh.abs() as f32);
    let fill = match b.fill {
        Fill::Colour { style, .. } => Some(style),
        Fill::None => None,
    };
    let geometry = if w > 0.0 && h > 0.0 {
        let options = options(style, fill, w.max(h));
        guarded(|| full_box(shape, w, h, options), w, h)
    } else if w > 0.0 || h > 0.0 {
        let options = options(style, None, 0.0);
        guarded(
            || Geometry {
                rough: sets(Generator::default().line(0.0, 0.0, w, h, &Some(options))),
                outline: vec![stroke(vec![
                    Op::Move(0.0, 0.0),
                    Op::Line(f64::from(w), f64::from(h)),
                ])],
                ..Geometry::default()
            },
            w,
            h,
        )
    } else {
        dot((0.0, 0.0), style.width)
    };
    let label = centred(b.label.as_deref(), (w / 2.0, h / 2.0), measure);
    let (geometry, block) = labelled(geometry, label);
    (origin, geometry, block)
}

/// An arrow from its resolved start: `generate` draws the shaft and heads over the span (see
/// [`shaft`]), a dot when both ends meet, and a label centred on the shaft's midpoint.
fn arrow(
    a: &Arrow,
    width_tenths: u16,
    board: &dyn Lookup,
    style: &Style,
    measure: &dyn TextMeasure,
    generate: impl FnOnce(f32, f32) -> Geometry,
) -> Shaped {
    let (start, end) = tips(a, width_tenths, board, measure);
    let (dx, dy) = ((end.0 - start.0) as f32, (end.1 - start.1) as f32);
    let geometry = if dx == 0.0 && dy == 0.0 {
        dot((0.0, 0.0), style.width)
    } else {
        // The fallback box spans both ends, so it is built at (0, 0) and moved there.
        let g = guarded(|| generate(dx, dy), dx.abs(), dy.abs());
        if g.fallback {
            shifted(g, dx.min(0.0), dy.min(0.0))
        } else {
            g
        }
    };
    let label = centred(a.label.as_deref(), (dx / 2.0, dy / 2.0), measure);
    let (geometry, block) = labelled(geometry, label);
    (start, geometry, block)
}

/// The shaft from (0, 0) to the span, one set per arrow or bar head and two per triangle or dot
/// head, its outline the plain shaft. The end head's sets are local to the span's end.
fn shaft(dx: f32, dy: f32, start: Head, end: Head, style: &Style) -> Geometry {
    let options = Some(options(style, None, 0.0));
    let mut rough = sets(Generator::default().line(0.0, 0.0, dx, dy, &options));
    // Heads point along the shaft into their tip, sized by the stroke but never past half of it.
    let len = dx.hypot(dy);
    let (ux, uy) = (dx / len, dy / len);
    let size = (4.0 * style.width).max(10.0).min(len / 2.0);
    rough.extend(head(start, (0.0, 0.0), (-ux, -uy), size, style));
    // The far head is drawn around (0, 0) and placed by its f64 origin, so its wings keep f32's
    // fine precision near zero instead of snapping to the coarse grid at the span's end.
    let mut far = head(end, (0.0, 0.0), (ux, uy), size, style);
    for set in &mut far {
        set.at = (f64::from(dx), f64::from(dy));
    }
    rough.extend(far);
    Geometry {
        rough,
        outline: vec![stroke(vec![
            Op::Move(0.0, 0.0),
            Op::Line(f64::from(dx), f64::from(dy)),
        ])],
        ..Geometry::default()
    }
}

/// One head at `tip`, pointing along the unit `dir`: its wings lie `size` back at 25 degrees
/// either side, a bar spans the same width across the tip, and a dot is a circle of that width
/// centred on it. A triangle or dot is a [`SetKind::Solid`] set and then its outline. Every
/// outline is [`SetKind::Undashed`], so a dashed arrow's head still draws solid.
fn head(kind: Head, tip: (f32, f32), dir: (f32, f32), size: f32, style: &Style) -> Vec<OpSet> {
    let mut sets = head_sets(kind, tip, dir, size, style);
    for set in sets.iter_mut().filter(|s| s.kind == SetKind::Stroke) {
        set.kind = SetKind::Undashed;
    }
    sets
}

/// The head's sets as roughr draws them, outlines still [`SetKind::Stroke`].
fn head_sets(kind: Head, tip: (f32, f32), dir: (f32, f32), size: f32, style: &Style) -> Vec<OpSet> {
    let (sin, cos) = 25f32.to_radians().sin_cos();
    let wing = |s: f32| {
        let (rx, ry) = (dir.0 * cos - s * dir.1 * sin, s * dir.0 * sin + dir.1 * cos);
        Point2D::new(tip.0 - size * rx, tip.1 - size * ry)
    };
    let (left, right, point) = (wing(1.0), wing(-1.0), Point2D::new(tip.0, tip.1));
    let generator = Generator::default();
    let options = Some(options(style, None, 0.0));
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
            let d = 2.0 * size * sin;
            let options = Some(filled_head(style, 0.5, false));
            solid_then_outline(generator.ellipse(tip.0, tip.1, d, d, &options))
        }
    }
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
fn solid_then_outline(d: Drawable<f32>) -> Vec<OpSet> {
    let outline = sets(d);
    let solid = outline.iter().flat_map(|s| &s.ops).enumerate();
    let solid = solid.map(|(i, op)| match *op {
        Op::Move(x, y) if i > 0 => Op::Line(x, y),
        Op::Move(..) | Op::Line(..) | Op::Cubic(_) => *op,
    });
    let solid = OpSet {
        kind: SetKind::Solid,
        ops: solid.collect(),
        at: (0.0, 0.0),
    };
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

fn full_box(shape: Shape, w: f32, h: f32, options: Options) -> Geometry {
    let corners = [(w / 2.0, 0.0), (w, h / 2.0), (w / 2.0, h), (0.0, h / 2.0)];
    let diamond: Vec<Point2D<f32>> = corners.iter().map(|&(x, y)| Point2D::new(x, y)).collect();
    let line_fill = matches!(
        options.fill_style,
        Some(RoughFill::Hachure | RoughFill::CrossHatch | RoughFill::ZigZag)
    );
    let rough = if line_fill && options.fill.is_some() {
        line_filled(shape, w, h, &diamond, options)
    } else {
        let generator = Generator::default();
        let options = Some(options);
        sets(match shape {
            Shape::Rect => generator.rectangle(0.0, 0.0, w, h, &options),
            Shape::Ellipse => generator.ellipse(w / 2.0, h / 2.0, w, h, &options),
            Shape::Diamond => generator.polygon(&diamond, &options),
        })
    };
    let outline = match shape {
        Shape::Rect => rect_ops(w, h),
        Shape::Ellipse => ellipse_ops((w / 2.0, h / 2.0), w / 2.0, h / 2.0),
        Shape::Diamond => {
            let mut ops = vec![Op::Move(f64::from(w / 2.0), 0.0)];
            ops.extend(
                corners
                    .iter()
                    .skip(1)
                    .map(|&(x, y)| Op::Line(f64::from(x), f64::from(y))),
            );
            ops.push(Op::Line(f64::from(w / 2.0), 0.0));
            ops
        }
    };
    Geometry {
        rough,
        outline: vec![stroke(outline)],
        ..Geometry::default()
    }
}

/// A line-filled box in the generator's set order, fill then outline. The outline is drawn first
/// on the one random stream, as the generator does, so it matches the generator's exactly and
/// only the fill, cut by [`hachure::fill`], differs.
fn line_filled(
    shape: Shape,
    w: f32,
    h: f32,
    diamond: &[Point2D<f32>],
    mut o: Options,
) -> Vec<OpSet> {
    let (outline, polygon) = match shape {
        Shape::Rect => {
            let corners = [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)];
            let polygon = corners.iter().map(|&(x, y)| Point2D::new(x, y)).collect();
            (renderer::rectangle(0.0, 0.0, w, h, &mut o), polygon)
        }
        Shape::Ellipse => {
            let params = renderer::generate_ellipse_params(w, h, &mut o);
            let drawn = renderer::ellipse_with_params(w / 2.0, h / 2.0, &mut o, &params);
            (drawn.opset, drawn.estimated_points)
        }
        Shape::Diamond => (renderer::polygon(diamond, &mut o), diamond.to_vec()),
    };
    let fill = hachure::fill(&polygon, &mut o);
    let stroked = o.stroke.is_some().then_some(outline);
    op_sets(std::iter::once(fill).chain(stroked))
}

/// A path's world origin and its vertices in world units local to it, consecutive repeats
/// dropped.
fn vertices(p: &Path) -> ((f64, f64), Vec<(f32, f32)>) {
    let origin = (f64::from(p.at.x), f64::from(p.at.y));
    let mut points = p.points.clone();
    points.dedup();
    let tenth = |v: i32| (f64::from(v) / 10.0) as f32;
    let vertices = points.iter().map(|q| (tenth(q.x), tenth(q.y))).collect();
    (origin, vertices)
}

/// The box around `vertices` as `(x0, y0, x1, y1)`, inverted (infinite) when there are none.
fn vertex_box(vertices: &[(f32, f32)]) -> (f32, f32, f32, f32) {
    vertices.iter().fold(
        (
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        ),
        |(a, b, c, d), &(x, y)| (a.min(x), b.min(y), c.max(x), d.max(y)),
    )
}

/// `generate` over `vertices` under [`guarded`]; the fallback box is the vertex AABB, so it is
/// built at (0, 0) and moved there.
fn guarded_over(
    vertices: &[(f32, f32)],
    generate: impl FnOnce(&[(f32, f32)]) -> Geometry,
) -> Geometry {
    let (x0, y0, x1, y1) = vertex_box(vertices);
    let g = guarded(|| generate(vertices), x1 - x0, y1 - y0);
    if g.fallback { shifted(g, x0, y0) } else { g }
}

/// A path from its origin: tenths become world units and consecutive repeats are dropped.
/// Under two vertices it is a dot; otherwise `generate` draws the vertices (see [`polyline`]).
fn path(
    p: &Path,
    style: &Style,
    generate: impl FnOnce(&[(f32, f32)]) -> Geometry,
) -> ((f64, f64), Geometry) {
    let (origin, vertices) = vertices(p);
    let geometry = match vertices.as_slice() {
        [] => dot((0.0, 0.0), style.width),
        [only] => dot(*only, style.width),
        _ => guarded_over(&vertices, generate),
    };
    (origin, geometry)
}

/// A freedraw as perfect-freehand ink: one closed polygon, painted and outlined alike, as wide
/// as the stroke times [`SIZE_FACTOR`], plus its spine over two or more distinct points. No
/// points inks a dot at the origin.
fn ink(p: &Path, style: &Style) -> ((f64, f64), Geometry) {
    let (origin, mut vertices) = vertices(p);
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
    let geometry = guarded_over(&vertices, |v| {
        let set = OpSet {
            kind: SetKind::Ink,
            ops: traced(&freehand::outline(v, &options)),
            at: (0.0, 0.0),
        };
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

/// A line as roughr's linear path; the outline is the vertices.
fn polyline(vertices: &[(f32, f32)], style: &Style) -> Geometry {
    let generator = Generator::default();
    let points: Vec<Point2D<f32>> = vertices.iter().map(|&(x, y)| Point2D::new(x, y)).collect();
    let options = options(style, None, 0.0);
    let rough = generator.linear_path(&points, false, &Some(options));
    Geometry {
        rough: sets(rough),
        outline: vec![stroke(traced(vertices))],
        ..Geometry::default()
    }
}

/// `vertices` as one subpath: a move to the first, then lines through the rest.
fn traced(vertices: &[(f32, f32)]) -> Vec<Op> {
    let mut ops = Vec::with_capacity(vertices.len());
    for (i, &(x, y)) in vertices.iter().enumerate() {
        let (x, y) = (f64::from(x), f64::from(y));
        ops.push(if i == 0 {
            Op::Move(x, y)
        } else {
            Op::Line(x, y)
        });
    }
    ops
}

/// roughr options for one call: the element's jitter, a dummy colour (paint applies the
/// element's own), and the capped hachure gap on a filled shape only.
fn options(style: &Style, fill: Option<FillStyle>, extent: f32) -> Options {
    let mut options = Options {
        seed: Some(style.seed),
        stroke_width: Some(style.width),
        roughness: Some(style.roughness),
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

fn sets(d: Drawable<f32>) -> Vec<OpSet> {
    op_sets(d.sets)
}

fn op_sets(sets: impl IntoIterator<Item = RoughOpSet<f32>>) -> Vec<OpSet> {
    sets.into_iter()
        .map(|s| OpSet {
            kind: match s.op_set_type {
                OpSetType::Path => SetKind::Stroke,
                OpSetType::FillPath => SetKind::Fill,
                OpSetType::FillSketch => SetKind::Sketch,
            },
            ops: s.ops.iter().map(op).collect(),
            at: (0.0, 0.0),
        })
        .collect()
}

/// One roughr op by its data's shape; a malformed one becomes NaN so [`checked`] rejects it.
fn op(o: &RoughOp<f32>) -> Op {
    match (&o.op, o.data.as_slice()) {
        (OpType::Move, &[x, y]) => Op::Move(f64::from(x), f64::from(y)),
        (OpType::LineTo, &[x, y]) => Op::Line(f64::from(x), f64::from(y)),
        (OpType::BCurveTo, &[a, b, c, d, e, f]) => Op::Cubic([a, b, c, d, e, f].map(f64::from)),
        _ => Op::Move(f64::NAN, f64::NAN),
    }
}

fn stroke(ops: Vec<Op>) -> OpSet {
    OpSet {
        kind: SetKind::Stroke,
        ops,
        at: (0.0, 0.0),
    }
}

/// The closed `w` x `h` box from (0, 0), clockwise.
fn rect_ops(w: f32, h: f32) -> Vec<Op> {
    let (w, h) = (f64::from(w), f64::from(h));
    vec![
        Op::Move(0.0, 0.0),
        Op::Line(w, 0.0),
        Op::Line(w, h),
        Op::Line(0.0, h),
        Op::Line(0.0, 0.0),
    ]
}

/// An ellipse as four quarter-arc cubics, starting at its rightmost point.
fn ellipse_ops((cx, cy): (f32, f32), rx: f32, ry: f32) -> Vec<Op> {
    const K: f32 = 0.552_284_8;
    let (kx, ky) = (K * rx, K * ry);
    vec![
        Op::Move(f64::from(cx + rx), f64::from(cy)),
        Op::Cubic([cx + rx, cy + ky, cx + kx, cy + ry, cx, cy + ry].map(f64::from)),
        Op::Cubic([cx - kx, cy + ry, cx - rx, cy + ky, cx - rx, cy].map(f64::from)),
        Op::Cubic([cx - rx, cy - ky, cx - kx, cy - ry, cx, cy - ry].map(f64::from)),
        Op::Cubic([cx + kx, cy - ry, cx + rx, cy - ky, cx + rx, cy].map(f64::from)),
    ]
}

/// A plain round dot at `centre`, the same set drawn rough and as the outline.
fn dot(centre: (f32, f32), stroke_width: f32) -> Geometry {
    let r = stroke_width.max(1.0) / 4.0;
    let set = stroke(ellipse_ops(centre, r, r));
    Geometry {
        rough: vec![set.clone()],
        outline: vec![set],
        ..Geometry::default()
    }
}

fn plain_box(w: f32, h: f32, label: Option<super::Label>) -> Geometry {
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
fn points(op: &Op) -> Vec<(f64, f64)> {
    match *op {
        Op::Move(x, y) | Op::Line(x, y) => vec![(x, y)],
        Op::Cubic([a, b, c, d, e, f]) => vec![(a, b), (c, d), (e, f)],
    }
}

fn shifted(mut g: Geometry, dx: f32, dy: f32) -> Geometry {
    // Ops built in f32 are moved in f32, so a shifted fallback box keeps its f32 values.
    let by = |v: f64, d: f32| f64::from(v as f32 + d);
    for set in g.rough.iter_mut().chain(&mut g.outline) {
        for op in &mut set.ops {
            *op = match *op {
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
            };
        }
    }
    g
}

/// The world AABB of every op coordinate, padded by half the stroke width, unioned with the
/// label's `block`.
fn bounds(origin: (f64, f64), g: &Geometry, stroke_width: f32, block: (f32, f32)) -> Rect {
    let label = g.label.as_ref().map(|l| {
        let (x, y) = (origin.0 + l.at.0, origin.1 + l.at.1);
        Rect::new(x, y, x + f64::from(block.0), y + f64::from(block.1))
    });
    let ops = ops_bounds(origin, g, stroke_width);
    match (ops, label) {
        (Some(a), Some(b)) => a.union(&b),
        (Some(r), None) | (None, Some(r)) => r,
        (None, None) => Rect::new(origin.0, origin.1, origin.0, origin.1),
    }
}

fn ops_bounds(origin: (f64, f64), g: &Geometry, stroke_width: f32) -> Option<Rect> {
    // Each set's points are local to its own origin, so place them in world space before folding.
    let all = g.rough.iter().chain(&g.outline).flat_map(|s| {
        let o = s.origin_in(origin);
        s.ops
            .iter()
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
    let pad = f64::from(stroke_width) / 2.0;
    Some(Rect::new(x0 - pad, y0 - pad, x1 + pad, y1 + pad))
}

#[cfg(test)]
mod tests;
