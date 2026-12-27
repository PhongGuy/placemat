//! Fills cut to the canvas, checked against the whole fill and against what GPUI really does.

use gpui_kit::{
    AppContext as _, Context, IntoElement, ParentElement as _, Render, Styled as _, div,
};
use placemat_core::board::{Boxed, Kind, Point as At, Size as Side};
use placemat_core::scene::sketch_px;

use super::*;
use crate::viewer::budget::tests::gpui_pick;
use crate::viewer::budget::{SHADE_WHOLE_MAX, cut_bracket};
use crate::viewer::cut::{Cut, Pen};
use crate::viewer::input::NOTCH_ZOOM;
use crate::viewer::open::OpenedBoard;

/// The canvas of a 1280 x 800 window, in logical px.
const CANVAS: (f64, f64) = (1280.0, 766.0);

/// `canvas` at device `scale` with the world point `centre` in its middle, at `zoom`.
fn centred(canvas: (f64, f64), scale: f64, zoom: f64, centre: (f64, f64)) -> View {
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
struct Shaped {
    at: (i32, i32),
    size: (i32, i32),
    style: FillStyle,
    tenths: u16,
}

impl Shaped {
    fn board(self) -> Board {
        let mut board = Board::new();
        board.insert(self.item("a")).unwrap();
        board
    }

    fn item(self, id: &str) -> BoardItem {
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
fn on_every_core<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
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
    cells: BTreeSet<u64>,
}

impl Charged {
    fn merge(&mut self, other: Charged) {
        self.views += other.views;
        self.breaches.extend(other.breaches);
        self.cells.extend(other.cells);
        self.least = match (self.least, other.least) {
            (Some(a), Some(b)) => Some((a.0.min(b.0), a.1.min(b.1))),
            (a, b) => a.or(b),
        };
    }

    /// Cuts `shape` in every one of `views` and holds each cut's price, curve floor and bracket
    /// against the path GPUI bins.
    fn of(shape: Shaped, views: &[View]) -> Charged {
        let mut found = Charged::default();
        let board = shape.board();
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
                for (what, bad) in [
                    ("shade", (cost.shade as f64) < e1),
                    ("bytes", cost.bytes < bytes),
                    ("curves over the bound", curves > most),
                    ("curves under the floor", curves < fewest),
                    ("pick outside the bracket", curves > 0 && outside(pick)),
                    ("not GPUI's own pick", cell.is_some_and(|c| c % pick != 0.0)),
                    ("no finite price", cost == PathCost::MAX),
                ] {
                    if bad {
                        found.breaches.push(format!(
                            "{what}: {shape:?} zoom {} scale {} at {:?}: {cost:?} for e1 {e1:.0}, \
                             {bytes} bytes; {curves} curves in {fewest}..{most}; cell {cell:?}, \
                             pick {pick} in {br:?}",
                            view.camera.zoom, view.scale, view.camera.origin
                        ));
                    }
                }
            }
        }
        found
    }

    /// `of` over `shapes`, in the views `views` gives each.
    fn all(shapes: &[Shaped], views: impl Fn(Shaped) -> Vec<View> + Sync) -> Charged {
        let mut all = Charged::default();
        for found in on_every_core(shapes, |&shape| Charged::of(shape, &views(shape))) {
            all.merge(found);
        }
        all
    }

    fn assert_held(&self, name: &str) {
        let (shade, bytes) = self.least.unwrap();
        println!(
            "PERF charge {name}: {} cuts, least price/real {shade:.2} shade, {bytes:.2} bytes, \
             cells {:?}, {} breaches",
            self.views,
            self.cells,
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

fn shapes(tenths: &[u16]) -> Vec<Shaped> {
    let mut shapes = Vec::new();
    for (at, size) in PLACES {
        for style in STYLES {
            shapes.extend(tenths.iter().map(|&tenths| Shaped {
                at,
                size,
                style,
                tenths,
            }));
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
fn at_notch(scene: &Scene, canvas: (f64, f64), scale: f64, notch: i32) -> View {
    let fit = Framing::default().camera_for(scene.bounds(), canvas).zoom;
    centred(canvas, scale, fit * NOTCH_ZOOM.powi(notch), (0.0, 0.0))
}

fn panned(mut view: View, dx: f64, dy: f64) -> View {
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
fn fresh_plan<'a>(
    scene: &'a Scene,
    board: &Board,
    view: View,
) -> (Vec<Planned<'a>>, PriceCache, CutStore) {
    let (mut prices, mut cuts) = (PriceCache::default(), CutStore::default());
    let hidden = BTreeSet::new();
    let planned = plan_cut(scene, board, view, None, &hidden, &mut prices, &mut cuts);
    (planned, prices, cuts)
}

/// How many of `planned` took the cut.
fn cut_items(planned: &[Planned<'_>]) -> usize {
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
    let (planned, prices, cuts) = fresh_plan(&scene, &board, view);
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
    drop(prices);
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
    // The small box on top takes the solo limit, so the cap holds for the one beneath.
    let top = Shaped {
        at: (-497, -2),
        size: (4, 4),
        style: FillStyle::Hachure,
        tenths: 10,
    };
    let mut board = hachured_box(1000);
    board.insert(top.item("top")).unwrap();
    let scene = Scene::build(&board, &MEASURE);
    // The box's left edge runs down the middle of the canvas.
    let view = centred(CANVAS, 2.0, 26.0, (-495.0, 0.0));
    let (planned, _, cuts) = fresh_plan(&scene, &board, view);
    let p = &planned[0];
    let e = board.get(p.item.id).unwrap();
    let cut = fresh_cut(&p.v.geometry.rough[0], e, p.v.origin, view);
    let fill = cut.cost(anchor(p.v.origin, view), clip_of(view)).shade;
    let outline = total(&p.rough[p.fill_sets()..]).shade;
    assert!(fill <= SHADE_CUT_MAX, "the hatching alone is under the cap");
    assert!(fill + outline > SHADE_CUT_MAX, "{fill} and {outline}");
    assert!(
        fill + outline < SHADE_MAX / 2,
        "the pool is not what refuses it"
    );
    assert_eq!((p.route, cuts.made()), (Route::Whole, 1));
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
