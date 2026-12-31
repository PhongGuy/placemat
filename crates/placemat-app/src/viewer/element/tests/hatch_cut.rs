//! Fills cut to the canvas, checked against the whole fill and against what GPUI really does.

use gpui_kit::{
    AppContext as _, Context, IntoElement, ParentElement as _, Render, Styled as _, div,
};
use placemat_core::board::{Boxed, Kind, Point as At, Size as Side};
use placemat_core::scene::sketch_px;

use super::board_util::{cross_hatched_box, cross_hatched_box_with_a_mark};
use super::*;
use crate::viewer::budget::tests::gpui_pick;
use crate::viewer::budget::{SHADE_WHOLE_MAX, cut_bracket, cut_cells, cut_slot_shade};
use crate::viewer::cut::{Cut, Pen};
use crate::viewer::input::NOTCH_ZOOM;
use crate::viewer::open::OpenedBoard;

/// The canvas of a 1280 x 800 window, in logical px.
pub(super) const CANVAS: (f64, f64) = (1280.0, 766.0);

/// `canvas` at device `scale` with the world point `centre` in its middle, at `zoom`.
pub(super) fn centred(canvas: (f64, f64), scale: f64, zoom: f64, centre: (f64, f64)) -> View {
    let zoom = zoom.clamp(Camera::MIN_ZOOM, Camera::MAX_ZOOM);
    let origin = (
        centre.0 - canvas.0 / 2.0 / zoom,
        centre.1 - canvas.1 / 2.0 / zoom,
    );
    View {
        camera: Camera::new(origin, zoom),
        viewport: canvas,
        scale,
        tags: TagColours::default(),
        appearance: Appearance::Light,
        faces: Faces::default(),
        moving: false,
    }
}

/// An item's origin in device px.
pub(super) fn anchor(origin: (f64, f64), view: View) -> (f64, f64) {
    let (x, y) = view.camera.to_screen(origin);
    (x * view.scale, y * view.scale)
}

/// `set`, a fill of the element `e` placed at `origin`, cut for `view`: apart from the planner's
/// own on purpose, so a fault there shows.
pub(super) fn fresh_cut(set: &OpSet, e: &BoardItem, origin: (f64, f64), view: View) -> Cut {
    let pen = Pen {
        width: sketch_px(e.stroke.width, view.camera.zoom),
        zoom: view.camera.zoom,
        scale: view.scale,
    };
    Cut::new(set, pen, anchor(origin, view), clip_of(view))
}

/// The one element of `board` as `scene` shows it.
fn only<'a>(scene: &'a Scene, board: &'a Board) -> (Visible<'a>, &'a BoardItem) {
    let v = scene.visible(scene.bounds().unwrap()).next().unwrap();
    let e = board.get(v.id).unwrap();
    (v, e)
}

/// A filled rect: its place and size in world units, its fill and its stroke in tenths.
#[derive(Clone, Copy, Debug)]
pub(super) struct Shaped {
    pub(super) at: (i32, i32),
    pub(super) size: (i32, i32),
    pub(super) style: FillStyle,
    pub(super) tenths: u16,
}

impl Shaped {
    /// The rect alone on a board, drawn with `seed`.
    pub(super) fn board(self, seed: u32) -> Board {
        let mut e = self.item("a");
        e.seed = placemat_core::board::Seed::new(seed).unwrap();
        let mut board = Board::new();
        board.insert(e).unwrap();
        board
    }

    pub(super) fn item(self, id: &str) -> BoardItem {
        let mut e = hachured_box(10).elements().next().unwrap().clone();
        let at = At::new(self.at.0, self.at.1);
        let mut body = Boxed::new(at, Side::new(self.size.0, self.size.1));
        body.fill = Fill::Colour {
            colour: Colour::rgb(0xa5, 0xd8, 0xff),
            style: self.style,
        };
        e.kind = Kind::Rect(body);
        (e.stroke.width, e.stroke.dash) = (self.tenths, placemat_core::board::Dash::Solid);
        e.id = placemat_core::board::ElementId::new(id).unwrap();
        e
    }
}

/// The least step between two tile corners along either axis: the cell GPUI used when tiles
/// touch, else a multiple of it. None for a single tile.
fn cell_of(tiles: &[PathTile]) -> Option<f64> {
    let step = |mut at: Vec<f32>| {
        at.sort_by(f32::total_cmp);
        let steps = at.windows(2).map(|w| w[1] - w[0]).filter(|d| *d > 0.5);
        steps.fold(f32::INFINITY, f32::min)
    };
    let x = step(tiles.iter().map(|t| t.reference.x).collect());
    let y = step(tiles.iter().map(|t| t.reference.y).collect());
    Some(f64::from(x.min(y))).filter(|c| c.is_finite())
}

/// GPUI's pick for `path` at `scale`, worked out from its real curves, and their count.
fn pick_of(path: &Path, scale: f64) -> (u64, f64) {
    let curves = curves_of(path);
    let mut span = (
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    );
    let mut l1 = 0.0;
    for c in &curves {
        let (x0, x1) = (c.p0.0.min(c.p1.0) * scale, c.p0.0.max(c.p1.0) * scale);
        let (y0, y1) = (c.p0.1 * scale, c.p1.1 * scale);
        span = (
            span.0.min(x0),
            span.1.min(y0),
            span.2.max(x1),
            span.3.max(y1),
        );
        l1 += x1 - x0 + y1 - y0;
    }
    let n = curves.len() as u64;
    (n, gpui_pick(n, l1, span.0, span.1, span.2, span.3))
}

/// `work` on each of `items`, one worker a core, in no set order.
pub(super) fn on_every_core<T: Sync, R: Send>(
    items: &[T],
    work: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    std::thread::scope(|s| {
        let turn = || {
            let mut done = Vec::new();
            while let Some(item) =
                items.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
            {
                done.push(work(item));
            }
            done
        };
        let handles: Vec<_> = (0..workers).map(|_| s.spawn(turn)).collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap())
            .collect()
    })
}

/// What checking cuts against GPUI found.
#[derive(Debug, Default)]
struct Charged {
    views: usize,
    breaches: Vec<String>,
    /// The lowest price over real use seen, shade then bytes.
    least: Option<(f64, f64)>,
    /// The lowest slot price over real shade.
    least_slot: Option<f64>,
    cells: BTreeSet<u64>,
    /// Cuts the slot prices at fewer cell sizes than the pool does, and at more than one size.
    dropped: usize,
    several: usize,
}

impl Charged {
    fn merge(&mut self, other: Charged) {
        self.views += other.views;
        self.breaches.extend(other.breaches);
        self.cells.extend(other.cells);
        self.dropped += other.dropped;
        self.several += other.several;
        self.least_slot = match (self.least_slot, other.least_slot) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        self.least = match (self.least, other.least) {
            (Some(a), Some(b)) => Some((a.0.min(b.0), a.1.min(b.1))),
            (a, b) => a.or(b),
        };
    }

    /// Cuts `shape`, drawn with `seed`, in every one of `views` and holds each cut's prices, curve
    /// floor and cells against the path GPUI bins.
    fn of(shape: Shaped, seed: u32, views: &[View]) -> Charged {
        let mut found = Charged::default();
        let board = shape.board(seed);
        let scene = Scene::build(&board, &MEASURE);
        let (v, e) = only(&scene, &board);
        for &view in views {
            let at = anchor(v.origin, view);
            for set in list_sets(v.geometry, List::Fill) {
                let cut = fresh_cut(set, e, v.origin, view);
                let cost = cut.cost(at, clip_of(view));
                let Some(path) = cut.place(at, (0.0, 0.0)) else {
                    assert_eq!(cut.segments(), 0, "{shape:?} {view:?}");
                    assert_eq!(cost, PathCost::new(0, 0), "{shape:?} {view:?}");
                    continue;
                };
                let (most, fewest) = cut.curves();
                let b = cut.bounds(at).unwrap();
                let (br, _) =
                    cut_bracket(most, fewest, b.width(), b.height(), cut.outline_l1()).unwrap();
                let outside = |c: f64| c < br.lo_cell() || c > br.hi_cell();
                let l1 = cut.outline_l1();
                let slot_br = cut_cells(most, fewest, b.width(), b.height(), l1).unwrap();
                let slot = cut_slot_shade(most, fewest, b, l1, clip_of(view));
                let unpriced = |c: f64| c < slot_br.lo_cell() || c > slot_br.hi_cell();
                found.dropped += usize::from(slot_br != br);
                found.several += usize::from(slot_br.lo != slot_br.hi);
                let (curves, pick) = pick_of(&path, view.scale);
                let (paints, listings, tiles) = binned(path, view);
                let bytes = 112 * paints.len() as u64 + 40 * listings + 56 * tiles.len() as u64;
                let e1 = e1_of(&paints, &tiles);
                let cell = cell_of(&tiles);
                found.views += 1;
                // A stub too short for an f32 step paints nothing, so GPUI picks no cell for it.
                if curves > 0 {
                    found.cells.insert(pick as u64);
                }
                let ratio = (
                    cost.shade as f64 / e1.max(1.0),
                    cost.bytes as f64 / bytes as f64,
                );
                let least = found.least.get_or_insert(ratio);
                *least = (least.0.min(ratio.0), least.1.min(ratio.1));
                let least_slot = found.least_slot.get_or_insert(f64::INFINITY);
                *least_slot = least_slot.min(slot as f64 / e1.max(1.0));
                for (what, bad) in [
                    ("shade", (cost.shade as f64) < e1),
                    ("bytes", cost.bytes < bytes),
                    ("curves over the bound", curves > most),
                    ("curves under the floor", curves < fewest),
                    ("pick outside the bracket", curves > 0 && outside(pick)),
                    ("not GPUI's own pick", cell.is_some_and(|c| c % pick != 0.0)),
                    ("no finite price", cost == PathCost::MAX),
                    ("slot price", (slot as f64) < e1),
                    (
                        "pick the slot has no price for",
                        curves > 0 && unpriced(pick),
                    ),
                    ("no finite slot price", slot == u64::MAX),
                ] {
                    if bad {
                        found.breaches.push(format!(
                            "{what}: {shape:?} seed {seed} zoom {} scale {} at {:?}: {cost:?} and \
                             slot {slot} for e1 {e1:.0}, {bytes} bytes; {curves} curves in \
                             {fewest}..{most}; cell {cell:?}, pick {pick} in {br:?}, {slot_br:?}",
                            view.camera.zoom, view.scale, view.camera.origin
                        ));
                    }
                }
            }
        }
        found
    }

    /// `of` over `shapes`, each with its seed, in the views `views` gives each.
    fn all(shapes: &[(Shaped, u32)], views: impl Fn(Shaped) -> Vec<View> + Sync) -> Charged {
        let mut all = Charged::default();
        for found in on_every_core(shapes, |&(shape, seed)| {
            Charged::of(shape, seed, &views(shape))
        }) {
            all.merge(found);
        }
        all
    }

    fn assert_held(&self, name: &str) {
        let (shade, bytes) = self.least.unwrap();
        println!(
            "PERF charge {name}: {} cuts, least price/real {shade:.2} shade, {bytes:.2} bytes, \
             {:.3} slot, cells {:?}, {} priced at fewer sizes, {} at several, {} breaches",
            self.views,
            self.least_slot.unwrap(),
            self.cells,
            self.dropped,
            self.several,
            self.breaches.len()
        );
        let shown = &self.breaches[..self.breaches.len().min(20)];
        assert!(
            shown.is_empty(),
            "{} breaches: {shown:#?}",
            self.breaches.len()
        );
    }
}

const STYLES: [FillStyle; 3] = [FillStyle::Hachure, FillStyle::CrossHatch, FillStyle::Zigzag];

/// The board's largest coordinate and side.
const FAR: i32 = 1 << 24;

/// Views of `shape` at each of `zooms`, a multiple of the zoom at which its longer side fills
/// the canvas: over its middle, its first corner and the middle of its right edge.
fn views_of(shape: Shaped, canvas: (f64, f64), scale: f64, zooms: &[f64]) -> Vec<View> {
    let (x, y) = (f64::from(shape.at.0), f64::from(shape.at.1));
    let (w, h) = (f64::from(shape.size.0), f64::from(shape.size.1));
    let fill = (canvas.0 / w)
        .max(canvas.1 / h)
        .min(canvas.0 / w.max(h) * 2.0);
    let centres = [
        (x + w / 2.0, y + h / 2.0),
        (x + 0.37, y + 0.61),
        (x + w, y + h / 2.0),
    ];
    zooms
        .iter()
        .flat_map(|z| centres.map(|c| centred(canvas, scale, fill * z, c)))
        .collect()
}

/// Every place and size the charge is tried on: small and large boxes, slivers both ways, the
/// largest box, and one at the far corner of the board.
const PLACES: [((i32, i32), (i32, i32)); 11] = [
    ((-20, -20), (40, 40)),
    ((-150, -100), (300, 200)),
    ((-500, -500), (1000, 1000)),
    ((-2000, -2000), (4000, 4000)),
    ((-50_000, -30_000), (100_000, 60_000)),
    ((-FAR / 2, -FAR / 2), (FAR, FAR)),
    ((0, 0), (4000, 3)),
    ((0, 0), (3, 4000)),
    ((0, 0), (FAR, 20)),
    ((0, 0), (20, FAR)),
    ((FAR - 4000, FAR - 4000), (4000, 4000)),
];

fn shapes(tenths: &[u16]) -> Vec<(Shaped, u32)> {
    let mut shapes = Vec::new();
    for (at, size) in PLACES {
        for style in STYLES {
            let shape = |tenths| Shaped {
                at,
                size,
                style,
                tenths,
            };
            shapes.extend(tenths.iter().map(|&tenths| (shape(tenths), 1)));
        }
    }
    shapes
}

#[test]
fn a_cuts_price_covers_what_gpui_really_does() {
    let found = Charged::all(&shapes(&[10]), |s| views_of(s, CANVAS, 2.0, &[1.3, 12.0]));
    found.assert_held("sample");
    assert!(found.views > 100, "only {} cuts", found.views);
    assert!(found.cells.len() > 2, "cells {:?}", found.cells);
}

/// The canvases of large windows, with their device scale.
pub(super) const LARGE: [((f64, f64), f64); 4] = [
    ((1920.0, 1046.0), 2.0),
    ((2560.0, 1406.0), 2.0),
    ((2560.0, 1406.0), 1.5),
    ((3840.0, 2126.0), 1.0),
];

/// What the slot's price is most likely to miss: large hatchings, boxes that are long and thin both
/// ways, where a size twice as large may win, and a few lines far apart, each with several seeds.
fn hard_shapes(tenths: &[u16], seeds: &[u32]) -> Vec<(Shaped, u32)> {
    let places = [
        ((-2000, -2000), (4000, 4000)),
        ((-4000, -4000), (8000, 8000)),
        ((0, 0), (4000, 12)),
        ((0, 0), (12, 4000)),
        ((0, 0), (9000, 90)),
        ((-30, -30), (60, 60)),
    ];
    let mut shapes = Vec::new();
    for (at, size) in places {
        for style in STYLES {
            for &tenths in tenths {
                let shape = Shaped {
                    at,
                    size,
                    style,
                    tenths,
                };
                shapes.extend(seeds.iter().map(|&seed| (shape, seed)));
            }
        }
    }
    shapes
}

#[test]
fn a_cuts_prices_cover_what_gpui_really_does_in_large_windows() {
    let mut all = Charged::default();
    // A canvas and a seed each, so that every shape meets one of both.
    for (n, (canvas, scale)) in (0_u32..).zip(LARGE) {
        let tenths = [5, 10, 20, 40][n as usize];
        let shapes = hard_shapes(&[tenths], &[2 + 5 * n]);
        all.merge(Charged::all(&shapes, |s| {
            views_of(s, canvas, scale, &[1.2, 6.0])
        }));
    }
    all.assert_held("large windows");
    assert!(all.views > 300, "only {} cuts", all.views);
    assert!(all.dropped > 100 && all.several > 10, "{all:?}");
    assert!(all.cells.len() > 2, "cells {:?}", all.cells);
}

#[test]
#[ignore = "the full sweep of the sample above; run in release"]
fn a_cuts_prices_cover_what_gpui_really_does_in_large_windows_everywhere() {
    let shapes = hard_shapes(&[5, 10, 20, 40, 160], &[1, 2, 3, 77, 40_961, 2_147_483_647]);
    for (canvas, scale) in LARGE.into_iter().chain([(CANVAS, 1.0), (CANVAS, 2.0)]) {
        let zooms = [0.6, 0.8, 1.0, 1.2, 1.5, 1.9, 2.4, 3.3, 5.0, 9.0, 20.0, 60.0];
        let found = Charged::all(&shapes, |s| views_of(s, canvas, scale, &zooms));
        found.assert_held(&format!("{canvas:?} x{scale}"));
    }
}

#[test]
#[ignore = "the full sweep of the sample above; run in release"]
fn a_cuts_price_covers_what_gpui_really_does_everywhere() {
    for scale in [1.0, 2.0] {
        for canvas in [CANVAS, (1280.0, 800.0), (2560.0, 1440.0)] {
            let zooms = [0.6, 1.0, 1.7, 3.0, 9.0, 40.0, 1e6];
            let found = Charged::all(&shapes(&[1, 10, 45, 999]), |s| {
                views_of(s, canvas, scale, &zooms)
            });
            found.assert_held(&format!("scale {scale} canvas {canvas:?}"));
        }
    }
}

#[test]
fn a_sliver_of_a_line_gets_a_finite_price_that_covers_gpuis() {
    // Just over the shortest piece the cut keeps.
    let set = OpSet::new(
        SetKind::Sketch,
        vec![Op::Move(100.0, 100.0), Op::Line(100.02, 100.02)],
    );
    let pen = Pen {
        width: 2.0,
        zoom: 1.0,
        scale: 2.0,
    };
    let view = centred(CANVAS, 2.0, 1.0, (640.0, 383.0));
    let cut = Cut::new(&set, pen, (0.0, 0.0), clip_of(view));
    assert_eq!(cut.segments(), 1);
    let cost = cut.cost((0.0, 0.0), clip_of(view));
    let (bytes, e1) = bin(cut.place((0.0, 0.0), (0.0, 0.0)).unwrap(), view);
    assert!(e1 > 0.0, "something is painted");
    assert!(
        cost.bytes >= bytes && cost.shade as f64 >= e1,
        "{cost:?} for {bytes}, {e1}"
    );
    assert!(
        Pools::default().fits_cut(cost.bytes, cost.shade),
        "{cost:?}"
    );
}

#[test]
fn a_round_capped_specks_price_covers_the_dot_it_draws() {
    let view = centred(CANVAS, 2.0, 1.0, (640.0, 383.0));
    let pen = Pen {
        width: 15.0,
        zoom: 1.0,
        scale: 2.0,
    };
    // A speck far from a line, at a length f32 keeps and one it does not.
    for length in [0.01, 1e-7] {
        let ops = vec![
            Op::Move(1200.0, 700.0),
            Op::Line(1200.0 + length, 700.0),
            Op::Move(20.0, 20.0),
            Op::Line(60.0, 50.0),
        ];
        let cut = Cut::new(
            &OpSet::new(SetKind::Sketch, ops),
            pen,
            (0.0, 0.0),
            clip_of(view),
        );
        assert_eq!(cut.pieces(), 2, "{length}");
        let cost = cut.cost((0.0, 0.0), clip_of(view));
        let path = cut.place((0.0, 0.0), (0.0, 0.0)).unwrap();
        let far = |c: &Curve| c.p0.0 > 1190.0;
        assert!(
            curves_of(&path).iter().any(far),
            "{length}: the speck draws a dot"
        );
        let (bytes, e1) = bin(path, view);
        assert!(
            cost.bytes >= bytes && cost.shade as f64 >= e1,
            "{length}: {cost:?}"
        );
    }
}

/// `scene` fitted to `canvas`, then `notch` wheel notches in about the middle.
pub(super) fn at_notch(scene: &Scene, canvas: (f64, f64), scale: f64, notch: i32) -> View {
    let fit = Framing::default().camera_for(scene.bounds(), canvas).zoom;
    centred(canvas, scale, fit * NOTCH_ZOOM.powi(notch), (0.0, 0.0))
}

pub(super) fn panned(mut view: View, dx: f64, dy: f64) -> View {
    view.camera.pan(dx, dy);
    view
}

/// The straight distance from `(x, y)` to the nearest chord of `curves`, where their winding steps.
fn to_edge(curves: &[Curve], (x, y): (f64, f64)) -> f64 {
    let mut near = f64::INFINITY;
    for c in curves {
        let (dy, dx) = (c.p1.1 - c.p0.1, c.p1.0 - c.p0.0);
        // The cut's curves are lines; a round cap's are short enough to stand for their chords.
        let t = (((x - c.p0.0) * dx + (y - c.p0.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        near = near.min((c.p0.0 + dx * t - x).hypot(c.p0.1 + dy * t - y));
    }
    near
}

/// `p`'s fill as it paints without a cut: its price through `prices` and its path.
fn whole_fill(
    p: &Planned<'_>,
    e: &BoardItem,
    view: View,
    prices: &mut PriceCache,
) -> (PathCost, Option<Path>) {
    let mut culls = Culls::default();
    let sets = list_sets(p.v.geometry, List::Fill);
    prices.begin(Key::new(1, view.camera.zoom, view.scale));
    let inside = within(item_reach(&p.v, view), clip_of(view));
    let priced = cached_list(
        prices,
        (List::Fill, sets),
        &p.v,
        || Some(e),
        view,
        inside,
        &mut culls,
    );
    let (kept, starts) = (culls.kept(priced[0].culled), culls.starts(priced[0].culled));
    let path = path_kept(
        &sets[0],
        None,
        &e.stroke,
        p.v.origin,
        view.camera,
        (0.0, 0.0),
        view.scale,
        kept,
        starts,
        None,
    );
    (PathCost::new(priced[0].bytes, priced[0].shade), path)
}

/// A point closer than this to an edge may fall on either side of it: the whole path's points
/// are f32 sums up to 2^17 px from the item, where f32 steps by 1/128 px.
const EDGE_PX: f64 = 1.0 / 64.0;

/// Asserts cut and whole fill of the 4,000-unit box wind alike at `points` places on the canvas
/// in each view, but at an edge. Prints how many points were tried, were inked and sat at an edge.
fn assert_winds_alike(scales: &[f64], notches: &[i32], pans: &[(f64, f64)], points: u32) {
    let board = cross_hatched_boxes(1, 4000);
    let scene = Scene::build(&board, &MEASURE);
    let (mut tried, mut inked, mut at_edge) = (0, 0, 0);
    let mut x = 0.5_f64;
    for (&scale, &notch) in scales
        .iter()
        .flat_map(|s| notches.iter().map(move |n| (s, n)))
    {
        for &(dx, dy) in pans {
            let view = panned(at_notch(&scene, CANVAS, scale, notch), dx, dy);
            let hidden = BTreeSet::new();
            let planned = plan(
                &scene,
                &board,
                view,
                None,
                &hidden,
                &mut PriceCache::default(),
            );
            let (p, e) = (&planned[0], board.get(planned[0].item.id).unwrap());
            let (_, whole) = whole_fill(p, e, view, &mut PriceCache::default());
            let set = &p.v.geometry.rough[0];
            let cut = fresh_cut(set, e, p.v.origin, view);
            let (a, b) = (
                curves_of(&whole.unwrap()),
                curves_of(&cut.place(anchor(p.v.origin, view), (0.0, 0.0)).unwrap()),
            );
            assert!(b.len() < a.len(), "notch {notch}: the cut dropped nothing");
            let mut next = || {
                x = (x * 1_103.515_245 + 0.123_45).fract();
                x
            };
            for _ in 0..points {
                let at = (next() * CANVAS.0, next() * CANVAS.1);
                let (whole, cut) = (winding(&a, at), winding(&b, at));
                tried += 1;
                inked += u32::from(whole != 0);
                if whole == cut {
                    continue;
                }
                let near = (to_edge(&a, at), to_edge(&b, at));
                println!(
                    "PERF winding scale {scale} notch {notch} {at:?}: {whole}, cut {cut}, edges {near:?} px off"
                );
                assert!(
                    near.0.max(near.1) < EDGE_PX,
                    "{at:?} winds {whole}, cut {cut}"
                );
                at_edge += 1;
            }
        }
    }
    println!("PERF winding: {tried} points, {inked} inked, {at_edge} at an edge");
    assert!(inked * 4 > tried, "{inked} of {tried} points inked");
    assert!(
        at_edge * 1000 <= tried,
        "{at_edge} of {tried} points at an edge"
    );
}

#[test]
fn a_cut_winds_as_the_whole_fill_does_on_the_canvas() {
    assert_winds_alike(&[2.0], &[8, 20, 54], &[(311.3, 127.7)], 400);
}

#[test]
#[ignore = "the full sweep of the sample above; run in release"]
fn a_cut_winds_as_the_whole_fill_does_at_every_fifth_notch() {
    let notches: Vec<i32> = (1..=11).map(|n| n * 5).collect();
    let pans = [(0.0, 0.0), (311.3, 127.7), (-640.0, 383.0)];
    assert_winds_alike(&[1.0, 2.0], &notches, &pans, 1000);
}

/// An idle repaint prices and strokes nothing, but a canvas moved in its window, as when a banner
/// opens over it, must carry the stored cut along.
#[test]
fn a_repaint_after_the_canvas_moved_paints_the_stored_cut_where_the_canvas_is() {
    let board = cross_hatched_boxes(1, 4000);
    let scene = Scene::build(&board, &MEASURE);
    let view = panned(at_notch(&scene, CANVAS, 2.0, 20), 311.3, 127.7);
    let (hidden, mut prices) = (BTreeSet::new(), PriceCache::default());
    let (mut cuts, mut outlines) = (CutStore::default(), OutlineCache::default());
    let key = Key::new(scene.generation(), view.camera.zoom, view.scale);
    let corners = [
        (0.0, 34.0),
        (0.0, 34.0),
        (0.0, 74.0),
        (260.0, 74.0),
        (0.0, 34.0),
    ];
    let mut painted = Vec::new();
    for corner in corners {
        let mut planned = plan(&scene, &board, view, None, &hidden, &mut prices);
        let p = &mut planned[0];
        (p.route, p.grant.detail) = (Route::Cut, Detail::Full);
        let (e, set) = (board.get(p.item.id).unwrap(), &p.v.geometry.rough[0]);
        let at = anchor(p.v.origin, view);
        let make = || {
            let cut = fresh_cut(set, e, p.v.origin, view);
            let cost = cut.cost(at, clip_of(view));
            vec![(cut, cost)]
        };
        cuts.begin(key, clip_of(view));
        assert_eq!(cuts.prices(p.v.rank, at, make).count(), 1);
        cuts.trim();
        outlines.begin(key);
        let culls = prices.culls();
        let got = set_path(&mut outlines, &mut cuts, p, culls, 0, set, e, view, corner);
        let want = fresh_cut(set, e, p.v.origin, view).place(at, corner);
        assert!(want.is_some(), "the box's hatching shows");
        assert_eq!(
            format!("{got:?}"),
            format!("{want:?}"),
            "canvas at {corner:?}"
        );
        assert_eq!(outlines.len(), 0, "the outline cache never sees a cut");
        painted.push(cuts.strokes());
    }
    assert_eq!(
        painted,
        [1, 1, 2, 3, 4],
        "only a moved canvas strokes again"
    );
    assert_eq!(cuts.made(), 1, "the cut itself holds");
}

/// One frame of `board` in `view` with the caches a fresh editor starts with.
pub(super) fn fresh_plan<'a>(
    scene: &'a Scene,
    board: &Board,
    view: View,
) -> (Vec<Planned<'a>>, PriceCache, CutStore) {
    plan_with(PriceCache::default(), scene, board, view)
}

/// `fresh_plan` pricing through `prices`.
pub(super) fn plan_with<'a>(
    mut prices: PriceCache,
    scene: &'a Scene,
    board: &Board,
    view: View,
) -> (Vec<Planned<'a>>, PriceCache, CutStore) {
    let (mut cuts, hidden) = (CutStore::default(), BTreeSet::new());
    let planned = plan_cut(scene, board, view, None, &hidden, &mut prices, &mut cuts);
    (planned, prices, cuts)
}

/// How many of `planned` took the cut.
pub(super) fn cut_items(planned: &[Planned<'_>]) -> usize {
    planned.iter().filter(|p| p.route == Route::Cut).count()
}

/// The last wheel notch before zoom 30 clamps, from `scene`'s fit.
fn last_notch(scene: &Scene, canvas: (f64, f64)) -> i32 {
    let zoom = |n| at_notch(scene, canvas, 1.0, n).camera.zoom;
    (0..200).find(|n| zoom(*n) >= Camera::MAX_ZOOM).unwrap()
}

#[test]
fn a_4000_box_keeps_its_hatching_at_every_wheel_notch() {
    let board = cross_hatched_boxes(1, 4000);
    let scene = Scene::build(&board, &MEASURE);
    let last = last_notch(&scene, CANVAS);
    assert!(last > 50, "{last} notches to zoom 30");
    for scale in [1.0, 2.0] {
        let mut cut = 0;
        for notch in 0..=last {
            let view = at_notch(&scene, CANVAS, scale, notch);
            let (planned, ..) = fresh_plan(&scene, &board, view);
            let p = &planned[0];
            let zoom = view.camera.zoom;
            assert_eq!(
                p.grant.detail,
                Detail::Full,
                "zoom {zoom} x{scale}: {:?}",
                p.cost
            );
            assert!(whole(&p.cost, &p.grant), "no budget notice at zoom {zoom}");
            cut += cut_items(&planned);
        }
        assert!(
            cut > 10,
            "only {cut} of the views at scale {scale} were cut"
        );
    }
}

/// `p`'s fill set as this frame prices it.
fn fill_price(p: &Planned<'_>) -> PathCost {
    PathCost::new(p.rough[0].bytes, p.rough[0].shade)
}

#[test]
fn a_dear_fill_is_cut_even_when_its_cut_charges_more() {
    let board = cross_hatched_boxes(1, 4000);
    let scene = Scene::build(&board, &MEASURE);
    let view = centred(CANVAS, 2.0, 0.3756, (0.0, 0.0));
    let (planned, ..) = fresh_plan(&scene, &board, view);
    let p = &planned[0];
    let e = board.get(p.item.id).unwrap();
    let (whole, _) = whole_fill(p, e, view, &mut PriceCache::default());
    assert!(whole.shade > SHADE_WHOLE_MAX, "{whole:?}");
    assert!(Pools::default().fits(whole.bytes, whole.shade), "{whole:?}");
    assert_eq!(p.route, Route::Cut);
    assert!(fill_price(p).shade > whole.shade, "{:?}", fill_price(p));
}

#[test]
fn a_cut_at_notch_5_bins_in_32_px_cells_where_the_whole_fill_needs_64() {
    let board = cross_hatched_boxes(1, 4000);
    let scene = Scene::build(&board, &MEASURE);
    let view = at_notch(&scene, CANVAS, 2.0, 5);
    let (planned, _, mut cuts) = fresh_plan(&scene, &board, view);
    let p = &planned[0];
    assert_eq!(p.route, Route::Cut);
    let cell = |path: Path| cell_of(&binned(path, view).2);
    let cut = cuts.path(p.v.rank, 0, (0.0, 0.0)).unwrap();
    assert_eq!(cell(cut), Some(32.0));
    let e = board.get(p.item.id).unwrap();
    let (_, whole) = whole_fill(p, e, view, &mut PriceCache::default());
    assert_eq!(cell(whole.unwrap()), Some(64.0));
}

#[test]
fn a_dear_fill_whose_cut_does_not_fit_still_paints_whole() {
    let board = cross_hatched_boxes(1, 4000);
    let scene = Scene::build(&board, &MEASURE);
    let view = centred((1280.0, 800.0), 2.0, 0.3255, (0.0, 0.0));
    let (planned, _, cuts) = fresh_plan(&scene, &board, view);
    let p = &planned[0];
    assert_eq!((p.route, p.grant.detail), (Route::Whole, Detail::Full));
    assert!(p.cost.full_shade > SHADE_WHOLE_MAX, "{:?}", p.cost);
    assert_eq!(
        (cuts.made(), cuts.len()),
        (1, 1),
        "one cut was tried and its price kept"
    );
    let e = board.get(p.item.id).unwrap();
    let (whole, _) = whole_fill(p, e, view, &mut PriceCache::default());
    assert_eq!(fill_price(p), whole, "priced on the whole fill");
}

#[test]
fn a_box_whose_outline_does_not_fit_leaves_the_one_beneath_its_cut() {
    // Dots along edges far past the canvas cost more than any frame has, so this box's hatching
    // is never looked at.
    let mut over = Shaped {
        at: (-2000, -2000),
        size: (2010, 2010),
        style: FillStyle::Hachure,
        tenths: 10,
    }
    .item("over");
    over.stroke.dash = placemat_core::board::Dash::Dotted;
    let mut board = hachured_box(1000);
    board.insert(over).unwrap();
    let scene = Scene::build(&board, &MEASURE);
    let view = centred(CANVAS, 2.0, 30.0, (0.0, 0.0));
    let (planned, prices, cuts) = fresh_plan(&scene, &board, view);
    let [under, over] = &planned[..] else {
        panic!("both boxes are in view")
    };
    assert!(
        matches!(over.fill, FillLook::Skipped { .. }),
        "{:?}",
        over.fill
    );
    assert_eq!(under.route, Route::Cut, "{:?}", under.cost);
    assert_eq!(cuts.made(), 1);
    let mut full = PriceCache::default();
    full.begin(Key::new(scene.generation(), view.camera.zoom, view.scale));
    let name = "a box under one whose outline does not fit";
    let cut = assert_as_the_three_steps(name, &planned, prices.culls(), &board, view, &mut full);
    assert_eq!(cut, 1);
}

#[test]
fn a_cut_whose_outline_takes_it_over_the_cap_is_refused() {
    // The small box on top is the first one shaded, so the cap holds for the one beneath.
    let top = Shaped {
        at: (-497, -2),
        size: (4, 4),
        style: FillStyle::Hachure,
        tenths: 10,
    };
    let mut board = hachured_box(1000);
    board.insert(top.item("top")).unwrap();
    // The slot paints the refused cut while it is free, and not once a shape on top has taken it.
    refuses_the_lowest_cut_and_ends(&board, Route::Cut);
    let mut ring = top.item("u");
    let mut body = Boxed::new(At::new(-485, -500), Side::new(1000, 1000));
    body.fill = Fill::None;
    ring.kind = Kind::Diamond(body);
    board.insert(ring).unwrap();
    refuses_the_lowest_cut_and_ends(&board, Route::Whole);
}

/// Asserts that only the cap refuses the cut of `board`'s lowest box, which is the one cut priced,
/// and that the box ends on `route`.
fn refuses_the_lowest_cut_and_ends(board: &Board, route: Route) {
    let scene = Scene::build(board, &MEASURE);
    // The box's left edge runs down the middle of the canvas.
    let view = centred(CANVAS, 2.0, 26.0, (-495.0, 0.0));
    let (planned, _, cuts) = fresh_plan(&scene, board, view);
    let spent = planned[1..].iter().map(granted_shade).max().unwrap();
    assert_eq!(spent > SHADE_MAX, route == Route::Whole, "{spent} on top");
    let p = &planned[0];
    let e = board.get(p.item.id).unwrap();
    let cut = fresh_cut(&p.v.geometry.rough[0], e, p.v.origin, view);
    let fill = cut.cost(anchor(p.v.origin, view), clip_of(view)).shade;
    let outline = total(&p.rough[p.fill_sets()..]).shade;
    assert!(fill <= SHADE_CUT_MAX, "the hatching alone is under the cap");
    assert!(fill + outline > SHADE_CUT_MAX, "{fill} and {outline}");
    let pool = planned[1].left.shade.min(SHADE_MAX / 2);
    assert!(fill + outline < pool, "the pool is not what refuses it");
    assert_eq!((p.route, cuts.made()), (route, 1));
}

/// The editor's canvas at a fixed size, inset from its window's left and top as beside a panel
/// and under a banner.
struct Inset {
    editor: Entity<BoardEditor>,
    view: Rc<ViewState>,
    by: (f32, f32),
}

impl Render for Inset {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let canvas = BoardElement::new(self.editor.clone(), Rc::clone(&self.view));
        let sized = div().w(px(640.0)).h(px(400.0)).child(canvas);
        div()
            .size_full()
            .pl(px(self.by.0))
            .pt(px(self.by.1))
            .child(sized)
    }
}

/// The store strokes only for a corner it has not just painted at, so asking for the path where
/// the canvas really is must find it stroked already.
#[gpui_kit::test]
fn the_canvas_strokes_its_cuts_where_it_sits_in_the_window(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::test::TestWindowExt as _;

    cx.update(|cx| {
        crate::theme::init_kit(cx);
        crate::theme::install(cx);
        crate::viewer::init(cx);
    });
    let mut opened = OpenedBoard::empty(&MEASURE);
    opened.loaded.board = cross_hatched_boxes(1, 4000);
    opened.scene = Scene::outline(&opened.loaded.board, &MEASURE);
    let camera = at_notch(&opened.scene, (640.0, 400.0), 1.0, 20).camera;
    let editor = cx.new(|cx| BoardEditor::new(opened, Arc::new(MEASURE), cx));
    let view = Rc::new(ViewState::default());
    view.framing.set(Framing::Placed(camera));
    let inset = cx.new(|_| Inset {
        editor,
        view: Rc::clone(&view),
        by: (12.0, 34.0),
    });
    let shown = inset.clone();
    let opening =
        cx.update(|cx| gpui_kit::open_window(gpui_kit::WindowOptions::default(), cx, |_, _| shown));
    cx.run_until_parked();
    drop(opening);
    let win = cx.windows()[0];
    for (by, strokes) in [((12.0, 34.0), 1), ((12.0, 74.0), 2), ((52.0, 74.0), 3)] {
        inset.update(cx, |i, cx| {
            i.by = by;
            cx.notify();
        });
        cx.update_window(win, |_, w, cx| w.render_frame(cx))
            .unwrap();
        cx.run_until_parked();
        let at = view.canvas.get().unwrap().origin;
        let mut cuts = view.cuts.borrow_mut();
        assert_eq!((cuts.len(), cuts.made()), (1, 1), "the box is cut once");
        assert_eq!(cuts.strokes(), strokes, "stroked once at each place");
        let corner = (f32::from(at.x), f32::from(at.y));
        assert_eq!(corner, by, "where the canvas sits");
        assert!(cuts.path(0, 0, corner).is_some());
        assert_eq!(cuts.strokes(), strokes, "painted for another corner");
    }
}

/// The curves `p`'s sets paint in `view`, through `held` and `cuts`.
pub(super) fn painted(
    p: &Planned<'_>,
    board: &Board,
    view: View,
    prices: &PriceCache,
    held: &mut OutlineCache,
    cuts: &mut CutStore,
) -> Vec<Vec<Curve>> {
    let e = board.get(p.item.id).unwrap();
    p.sets()
        .enumerate()
        .map(|(i, set)| {
            let culls = prices.culls();
            let path = set_path(held, cuts, p, culls, i, set, e, view, (0.0, 34.0));
            path.map_or(Vec::new(), |path| curves_of(&path))
        })
        .collect()
}

#[test]
fn a_cut_fill_paints_its_priced_cut_and_the_outline_cache_never_holds_it() {
    let board = cross_hatched_boxes(1, 4000);
    let scene = Scene::build(&board, &MEASURE);
    let view = at_notch(&scene, CANVAS, 2.0, 15);
    let (mut prices, mut cuts) = (PriceCache::default(), CutStore::default());
    let mut held = OutlineCache::default();
    let mut frames = Vec::new();
    // The outline cache traces on a key's second frame, and paints from what it holds after.
    for _ in 0..3 {
        let hidden = BTreeSet::new();
        let planned = plan_cut(&scene, &board, view, None, &hidden, &mut prices, &mut cuts);
        let p = &planned[0];
        assert!(
            p.is_cut(0) && !p.is_cut(1),
            "one fill set, then the outline"
        );
        held.begin(Key::new(scene.generation(), view.camera.zoom, view.scale));
        frames.push(painted(p, &board, view, &prices, &mut held, &mut cuts));
        let e = board.get(p.item.id).unwrap();
        let at = anchor(p.v.origin, view);
        let fresh = fresh_cut(&p.v.geometry.rough[0], e, p.v.origin, view);
        let want = curves_of(&fresh.place(at, (0.0, 34.0)).unwrap());
        assert!(
            frames.last().unwrap()[0] == want,
            "the path is the priced cut's"
        );
    }
    assert!(frames[0] == frames[1] && frames[1] == frames[2]);
    assert_eq!(
        (cuts.made(), cuts.strokes()),
        (1, 1),
        "one cut, stroked once"
    );
    assert!(held.traces() < frames[0].len(), "{} traced", held.traces());
}

#[test]
fn a_fill_built_on_demand_is_cut_as_one_the_scene_holds() {
    let board = cross_hatched_boxes(1, 4000);
    let (full, lean) = (
        Scene::build(&board, &MEASURE),
        Scene::outline(&board, &MEASURE),
    );
    let view = at_notch(&full, CANVAS, 2.0, 15);
    let (planned, prices, mut cuts) = fresh_plan(&full, &board, view);
    let mut held = OutlineCache::default();
    let want = painted(&planned[0], &board, view, &prices, &mut held, &mut cuts);
    let (mut prices, mut cuts) = (PriceCache::default(), CutStore::default());
    let (mut fills, hidden) = (FillStore::default(), BTreeSet::new());
    let built = super::super::plan(
        &lean,
        &board,
        view,
        None,
        &hidden,
        &mut Previews::default(),
        &mut prices,
        &mut fills,
        &mut cuts,
    );
    assert_eq!(
        (built[0].route, built[0].cost),
        (Route::Cut, planned[0].cost)
    );
    let got = painted(&built[0], &board, view, &prices, &mut held, &mut cuts);
    assert!(got == want, "both scenes paint the same curves");
}

/// How many of `planned` paint hatched, as an outline and as a dot.
fn details(planned: &[Planned<'_>]) -> [usize; 3] {
    [Detail::Full, Detail::Simple, Detail::Dot]
        .map(|d| planned.iter().filter(|p| p.grant.detail == d).count())
}

#[test]
fn a_pool_cut_never_costs_a_stack_its_outlines() {
    let board = stacked_hachure_boxes(1000);
    let scene = Scene::build(&board, &MEASURE);
    // At scale 2 the slot hatches one box more.
    for (scale, want) in [(1.0, [9, 17, 74]), (2.0, [2, 30, 68])] {
        let mut view = fitted(&scene);
        view.scale = scale;
        for (dx, dy) in &STEPS[..3] {
            view.camera.pan(*dx, *dy);
        }
        let (planned, ..) = fresh_plan(&scene, &board, view);
        assert_eq!(details(&planned), want, "scale {scale}");
        assert_the_rule(&format!("small stacked, third pan, x{scale}"), &planned);
    }
}

#[test]
fn a_stack_zoomed_in_shows_every_box_that_is_cheap_to_cut() {
    let board = stacked_hachure_boxes(1000);
    let scene = Scene::build(&board, &MEASURE);
    for (scale, want) in [(1.0, 35..=37), (2.0, 9..=9)] {
        let mut view = at_max_zoom(&scene);
        view.scale = scale;
        let (planned, ..) = fresh_plan(&scene, &board, view);
        let shades: Vec<u64> = planned
            .iter()
            .filter(|p| p.route == Route::Cut && p.raised.is_none())
            .map(|p| p.cost.full_shade)
            .collect();
        let raised = planned.iter().filter(|p| p.raised.is_some());
        assert_eq!(raised.count(), 1, "x{scale}: the slot hatches one more");
        assert!(
            want.contains(&shades.len()),
            "x{scale}: {} cuts, {shades:?}",
            shades.len()
        );
        assert_the_rule(&format!("small stacked at zoom 30, x{scale}"), &planned);
    }
}

#[test]
fn a_sliver_of_hatching_leaves_the_box_beneath_its_own_cut() {
    let over = Shaped {
        at: (100, 100),
        size: (4000, 4000),
        style: FillStyle::Hachure,
        tenths: 10,
    };
    // One box of the small stack, whose cut charges under the cap at this zoom.
    let mut board = hachured_box(1000);
    board.insert(over.item("over")).unwrap();
    let scene = Scene::build(&board, &MEASURE);
    let mut slivers = 0;
    // The canvas is 42 x 25 units here; its bottom right reaches a little over the upper box's
    // top left corner, where the hatch lines are short.
    for step in 1..=24 {
        let reach = f64::from(step) * 0.5;
        let centre = (
            100.0 - CANVAS.0 / 60.0 + reach,
            100.0 - CANVAS.1 / 60.0 + reach,
        );
        let view = centred(CANVAS, 2.0, 30.0, centre);
        let (planned, _, cuts) = fresh_plan(&scene, &board, view);
        let [under, over] = &planned[..] else {
            panic!("both boxes are in view")
        };
        let e = board.get(over.item.id).unwrap();
        let lines = fresh_cut(&over.v.geometry.rough[0], e, over.v.origin, view).segments();
        if over.route == Route::Cut && (1..=2).contains(&lines) {
            slivers += 1;
            assert_ne!(fill_price(over), PathCost::MAX);
            assert_eq!(
                under.route,
                Route::Cut,
                "at {reach} units: {:?}",
                under.cost
            );
            assert_eq!(cuts.made(), 2);
        }
    }
    assert!(
        slivers > 0,
        "no view showed only a line or two of the upper box"
    );
}

#[test]
fn a_frame_tries_at_most_one_cut_it_does_not_paint() {
    let board = cross_hatched_boxes(13, 4000);
    let scene = Scene::build(&board, &MEASURE);
    let (mut refused, mut several) = (0, 0);
    for scale in [1.0, 2.0] {
        for notch in (1..=54).step_by(4) {
            let view = at_notch(&scene, CANVAS, scale, notch);
            let (planned, _, cuts) = fresh_plan(&scene, &board, view);
            let painted = cut_items(&planned);
            assert!(
                (painted..=painted + 1).contains(&cuts.made()),
                "notch {notch} x{scale}: {} cuts for {painted} painted",
                cuts.made()
            );
            assert_the_rule(&format!("13 boxes at notch {notch} x{scale}"), &planned);
            refused += cuts.made() - painted;
            several += usize::from(painted > 1);
        }
    }
    assert!(
        refused > 0 && several > 0,
        "{refused} refused, {several} views with several cuts"
    );
}

#[test]
fn an_identical_repaint_cuts_nothing_and_a_pan_a_resize_and_a_zoom_do() {
    let board = cross_hatched_boxes(13, 4000);
    let scene = Scene::build(&board, &MEASURE);
    let view = at_notch(&scene, CANVAS, 2.0, 13);
    let (mut prices, mut cuts) = (PriceCache::default(), CutStore::default());
    let mut made = |view: View| {
        let before = cuts.made();
        let hidden = BTreeSet::new();
        plan_cut(&scene, &board, view, None, &hidden, &mut prices, &mut cuts);
        cuts.made() - before
    };
    let first = made(view);
    assert!(first > 1, "one painted and one refused");
    assert_eq!(
        made(view),
        0,
        "an identical repaint, the refused cut included"
    );
    assert_eq!(made(panned(view, 1.0, 0.0)), first, "a pan");
    let mut wider = panned(view, 1.0, 0.0);
    wider.viewport.0 += 1.0;
    assert_eq!(made(wider), first, "a resize");
    let zoom = wider.camera.zoom.next_up();
    wider.camera = Camera::new(wider.camera.origin, zoom);
    assert_eq!(made(wider), first, "a zoom");
    assert_eq!(made(wider), 0);
}

/// What one view of the lone box really costs GPUI on the route the plan took.
#[derive(Clone, Copy, Debug)]
struct Real {
    view: View,
    cut: bool,
    /// The whole item's e1 on that route.
    e1: f64,
    /// Its e1 painted whole, when an empty frame would grant that.
    whole: Option<f64>,
}

/// What `p`'s fill sets and its outline sets cost GPUI, as the frame paints them.
fn set_e1s(
    p: &Planned<'_>,
    e: &BoardItem,
    view: View,
    prices: &PriceCache,
    cuts: &mut CutStore,
) -> [f64; 2] {
    let (culls, mut held) = (prices.culls(), OutlineCache::default());
    let mut sets = [0.0; 2];
    for (i, set) in p.sets().enumerate() {
        let path = set_path(&mut held, cuts, p, culls, i, set, e, view, (0.0, 0.0));
        sets[usize::from(i >= p.fill_sets())] += path.map_or(0.0, |path| bin(path, view).1);
    }
    sets
}

fn real_cost(scene: &Scene, board: &Board, view: View) -> Real {
    let (planned, prices, mut cuts) = fresh_plan(scene, board, view);
    let p = &planned[0];
    let e = board.get(p.item.id).unwrap();
    assert_eq!(p.grant.detail, Detail::Full, "{view:?}: {:?}", p.cost);
    let sets = set_e1s(p, e, view, &prices, &mut cuts);
    let cut = p.route == Route::Cut;
    let whole = if cut {
        let (fill, path) = whole_fill(p, e, view, &mut PriceCache::default());
        let rest = total(&p.rough[p.fill_sets()..]);
        Pools::default()
            .fits(fill.bytes + rest.bytes, fill.shade + rest.shade)
            .then(|| path.map_or(0.0, |path| bin(path, view).1) + sets[1])
    } else {
        Some(sets[0] + sets[1])
    };
    Real {
        view,
        cut,
        e1: sets[0] + sets[1],
        whole,
    }
}

/// The most a view may cost, set from the dearest one that paints whole: 1.3128e9 (seed 1, scale 2,
/// zoom 0.2558), timed on the GPU at 6.17 ms, the median p95 of 10 steady bursts, where 8 ms is
/// the limit.
const REAL_MAX: f64 = 1.5e9;

/// The most a view may cost on its route, as a multiple of what it costs painted whole.
const OVER_WHOLE_MAX: f64 = 1.02;

/// Where the middle of the canvas lies from the box's.
#[derive(Clone, Copy, Debug)]
enum Pan {
    /// In canvas sizes.
    Canvas(f64, f64),
    /// In box widths.
    Box(f64, f64),
}

/// `real_cost` of the lone box at each of `zooms` and each of `pans`.
fn real_costs(canvas: (f64, f64), scale: f64, zooms: &[f64], pans: &[Pan]) -> Vec<Real> {
    let board = cross_hatched_boxes(1, 4000);
    let scene = Scene::build(&board, &MEASURE);
    let at = |zoom: f64, pan: Pan| match pan {
        Pan::Canvas(x, y) => (x * canvas.0 / zoom, y * canvas.1 / zoom),
        Pan::Box(x, y) => (x * 4000.0, y * 4000.0),
    };
    let mut views = Vec::new();
    for &zoom in zooms {
        views.extend(
            pans.iter()
                .map(|&pan| centred(canvas, scale, zoom, at(zoom, pan))),
        );
    }
    let costs = on_every_core(&views, |&view| real_cost(&scene, &board, view));
    let most = |v: &mut dyn Iterator<Item = f64>| v.fold(0.0, f64::max);
    println!(
        "PERF real {canvas:?} x{scale}: {} views, {} cut, most e1 {:.3e}, most over whole {:.4}",
        costs.len(),
        costs.iter().filter(|r| r.cut).count(),
        most(&mut costs.iter().map(|r| r.e1)),
        most(&mut costs.iter().filter_map(|r| Some(r.e1 / r.whole?)))
    );
    let dearest = costs.iter().max_by(|a, b| a.e1.total_cmp(&b.e1)).unwrap();
    println!(
        "PERF dearest: {}, zoom {}, camera origin {:?}",
        if dearest.cut { "cut" } else { "whole" },
        dearest.view.camera.zoom,
        dearest.view.camera.origin
    );
    costs
}

fn assert_real_costs(canvas: (f64, f64), costs: &[Real]) {
    assert!(
        costs.iter().any(|r| r.cut && r.whole.is_some()),
        "no route changed"
    );
    for r in costs {
        if canvas == CANVAS {
            assert!(r.e1 <= REAL_MAX, "{:?}: {r:?}", r.view);
        }
        if let Some(whole) = r.whole.filter(|_| canvas != CANVAS) {
            assert!(r.e1 <= whole * OVER_WHOLE_MAX, "{:?}: {r:?}", r.view);
        }
    }
}

/// The seventeen pans the limits were measured over: a quarter canvas apart from the middle
/// outward, then the box's corner at mid canvas.
fn pans() -> Vec<Pan> {
    let steps = [0.0, 0.25, 0.5, 0.75];
    let grid = steps.iter().flat_map(|y| steps.map(|x| Pan::Canvas(x, *y)));
    grid.chain([Pan::Box(-0.5, -0.5)]).collect()
}

/// Seventeen more, placed on the box; the 1.252e9 view pinned below is one of them.
fn more_pans() -> Vec<Pan> {
    let steps = [-0.37, -0.13, 0.11, 0.41];
    let grid = steps.iter().flat_map(|x| steps.map(|y| Pan::Box(*x, y)));
    grid.chain([Pan::Box(0.0, 0.0)]).collect()
}

/// The zooms from one to the other, 1% apart.
fn zooms(from: f64, to: f64) -> Vec<f64> {
    let steps = (0..).map(|n| from * 1.01_f64.powi(n));
    steps.take_while(|z| *z < to).chain([to]).collect()
}

/// How many places of the box `box_grid` takes along each side.
const GRID: i32 = 32;

/// The box's places, evenly over it, for the zooms where a whole fill just under the route's
/// limit costs the most.
fn box_grid() -> Vec<(f64, f64)> {
    let place = |i: i32| f64::from(i) / f64::from(GRID - 1) - 0.5;
    let grid = (0..GRID).flat_map(|x| (0..GRID).map(move |y| (place(x), place(y))));
    grid.collect()
}

#[test]
fn the_lone_box_costs_no_more_than_the_limits_measured_for_it() {
    // The dearest places of the full sweep at scale 2: about where a cut first needs 32 px
    // cells, and where the whole fill last fits a frame.
    for canvas in [CANVAS, (1280.0, 800.0)] {
        let costs = real_costs(canvas, 2.0, &[0.2816, 0.358, 0.455], &pans()[..3]);
        assert_real_costs(canvas, &costs);
    }
}

#[test]
fn a_dear_view_paints_whole_within_the_limit() {
    let board = cross_hatched_boxes(1, 4000);
    let scene = Scene::build(&board, &MEASURE);
    let mut view = centred(CANVAS, 2.0, 0.263_156_664_911_718_13, (0.0, 0.0));
    view.camera = Camera::new(
        (-1_992.011_365_604_981_2, 184.593_198_395_769_15),
        view.camera.zoom,
    );
    let real = real_cost(&scene, &board, view);
    assert!(!real.cut, "{real:?}");
    assert!((1.2e9..=REAL_MAX).contains(&real.e1), "{real:?}");
}

#[test]
#[ignore = "the full sweep of the samples above; run in release"]
fn the_lone_box_costs_no_more_than_the_limits_anywhere() {
    let all = zooms(0.175, Camera::MAX_ZOOM);
    let pans = [pans(), more_pans()].concat();
    for scale in [1.0, 2.0] {
        assert_real_costs(CANVAS, &real_costs(CANVAS, scale, &all, &pans));
    }
    let tall = (1280.0, 800.0);
    let notches: Vec<f64> = (0..=54).map(|n| 0.175 * NOTCH_ZOOM.powi(n)).collect();
    assert_real_costs(tall, &real_costs(tall, 2.0, &notches, &pans));
    let grid: Vec<Pan> = box_grid().iter().map(|at| Pan::Box(at.0, at.1)).collect();
    assert_real_costs(CANVAS, &real_costs(CANVAS, 2.0, &zooms(0.25, 0.30), &grid));
}

/// A view of a lone box at scale 2 that paints whole, and what that costs GPUI.
#[derive(Clone, Copy, Debug)]
struct Whole {
    e1: f64,
    zoom: f64,
    /// The board point at the middle of the canvas.
    centre: (f64, f64),
}

impl Whole {
    /// None where the plan does not paint the box whole.
    fn at(scene: &Scene, board: &Board, zoom: f64, centre: (f64, f64)) -> Option<Whole> {
        let view = centred(CANVAS, 2.0, zoom, centre);
        let (planned, prices, mut cuts) = fresh_plan(scene, board, view);
        let p = planned.last()?;
        if (p.route, p.grant.detail) != (Route::Whole, Detail::Full) {
            return None;
        }
        let e = board.get(p.item.id).unwrap();
        let [fill, outline] = set_e1s(p, e, view, &prices, &mut cuts);
        Some(Whole {
            e1: fill + outline,
            zoom,
            centre,
        })
    }

    /// The dearest view uphill from this one that still paints whole. Tries every neighbour a
    /// step away in pan and zoom at once, since the dearest views lie along the route's limit,
    /// and halves the steps when none is dearer.
    fn climb(mut self, scene: &Scene, board: &Board) -> Whole {
        let mut pan = 4000.0 / f64::from(GRID - 1) / 2.0;
        let mut ratio = 0.005;
        while pan * self.zoom * 2.0 >= 1.0 || ratio >= 1e-4 {
            let steps = [-1.0, 0.0, 1.0];
            let near = steps
                .iter()
                .flat_map(|z| steps.iter().flat_map(move |x| steps.map(|y| (*z, *x, y))));
            let dearest = near
                .filter_map(|(z, x, y)| {
                    let centre = (self.centre.0 + x * pan, self.centre.1 + y * pan);
                    Whole::at(scene, board, self.zoom * (1.0 + z * ratio), centre)
                })
                .max_by(|a, b| a.e1.total_cmp(&b.e1))
                .filter(|w| w.e1 > self.e1);
            match dearest {
                Some(w) => self = w,
                None => (pan, ratio) = (pan / 2.0, ratio / 2.0),
            }
        }
        self
    }
}

#[test]
#[ignore = "a local search for the view to time on the GPU; run in release"]
fn the_dearest_whole_view_of_any_seed_is_within_the_limit() {
    let mut best: Option<(u32, Whole)> = None;
    for seed in 1..=13 {
        let board = cross_hatched_box(seed);
        let scene = Scene::build(&board, &MEASURE);
        let mut views = Vec::new();
        for zoom in zooms(0.25, 0.30) {
            views.extend(
                box_grid()
                    .iter()
                    .map(|at| (zoom, (at.0 * 4000.0, at.1 * 4000.0))),
            );
        }
        let mut found: Vec<Whole> = on_every_core(&views, |v| Whole::at(&scene, &board, v.0, v.1))
            .into_iter()
            .flatten()
            .collect();
        found.sort_by(|a, b| b.e1.total_cmp(&a.e1));
        found.truncate(16);
        let grid = found[0].e1;
        let climbed = on_every_core(&found, |w| w.climb(&scene, &board));
        let w = climbed
            .into_iter()
            .max_by(|a, b| a.e1.total_cmp(&b.e1))
            .unwrap();
        println!(
            "PERF seed {seed}: grid {grid:.4e}, found {:.4e}, zoom {}, centre {:?}",
            w.e1, w.zoom, w.centre
        );
        if best.is_none_or(|(_, b)| w.e1 > b.e1) {
            best = Some((seed, w));
        }
    }
    let (seed, w) = best.unwrap();
    println!(
        "PERF dearest whole: e1 {:.4e}, seed {seed}, zoom {}, camera origin {:?}",
        w.e1,
        w.zoom,
        centred(CANVAS, 2.0, w.zoom, w.centre).camera.origin
    );
    assert!(w.e1 <= REAL_MAX, "seed {seed}: {w:?}");
}

#[test]
fn the_gpu_frames_take_the_route_they_are_timed_for() {
    let board = cross_hatched_boxes(1, 4000);
    let scene = Scene::build(&board, &MEASURE);
    let tall = (1280.0, 800.0);
    for (canvas, notch) in [(CANVAS, 4), (CANVAS, 5), (CANVAS, 8), (tall, 7), (tall, 12)] {
        let view = at_notch(&scene, canvas, 2.0, notch);
        let (planned, ..) = fresh_plan(&scene, &board, view);
        let p = &planned[0];
        assert_eq!(
            (p.route, p.grant.detail),
            (Route::Cut, Detail::Full),
            "canvas {canvas:?} notch {notch}, zoom {}: {:?}",
            view.camera.zoom,
            p.cost
        );
    }
}

/// What `the_dearest_whole_view_of_any_seed_is_within_the_limit` found, for seed 1 at zoom 0.25589
/// with the camera at (-2051.5, 59.7).
const DEAREST_E1: f64 = 1.3128e9;

/// The burst's drag from the zoomed view to the dearest one, in logical px.
pub(super) const DRAG: (f64, f64) = (-115.0, -451.0);

#[test]
fn the_gpu_frames_off_the_middle_are_the_dearest_view() {
    // The burst's own steps: fit, five notches in at the middle, a drag, then the timed pan. The
    // dear band is narrow: a pan down would leave it for the cut on its first step.
    let board = cross_hatched_box_with_a_mark();
    let scene = Scene::build(&board, &MEASURE);
    let mut camera = Framing::default().camera_for(scene.bounds(), CANVAS);
    camera.zoom_about((CANVAS.0 / 2.0, CANVAS.1 / 2.0), NOTCH_ZOOM.powi(5));
    camera.pan(DRAG.0, DRAG.1);
    let mut view = centred(CANVAS, 2.0, camera.zoom, (0.0, 0.0));
    view.camera = camera;
    for step in 0..=30 {
        let view = panned(view, f64::from(step), 0.0);
        let (planned, prices, mut cuts) = fresh_plan(&scene, &board, view);
        let p = planned.last().unwrap();
        assert_eq!((p.route, p.grant.detail), (Route::Whole, Detail::Full));
        let e = board.get(p.item.id).unwrap();
        let e1: f64 = set_e1s(p, e, view, &prices, &mut cuts).iter().sum();
        assert!(
            (e1 / DEAREST_E1 - 1.0).abs() < 0.01,
            "step {step}, zoom {}, e1 {e1:.4e}",
            camera.zoom
        );
    }
}
