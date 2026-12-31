//! The second price of a cut, the one the free slot goes by, on boxes alone on a board.

use super::hatch_cut::{
    CANVAS, LARGE, Shaped, anchor, centred, fresh_cut, fresh_plan, on_every_core, painted,
};
use super::replay::Seen;
use super::*;
use crate::viewer::budget::{
    SHADE_SLOT_CUT_MAX, SHADE_SLOT_LINE_MAX, SHADE_WHOLE_MAX, cut_line_shade, cut_slot_shade,
};
use crate::viewer::cut::Cut;

/// What `cut` charges the free slot, apart from the planner's own on purpose.
pub(super) fn slot_shade_of(cut: &Cut, at: (f64, f64), clip: Rect) -> u64 {
    let (most, fewest) = cut.curves();
    cut.bounds(at).map_or(0, |b| {
        cut_slot_shade(most, fewest, b, cut.outline_l1(), clip)
    })
}

/// The line `cut` draws as the free slot weighs it, apart from the planner's own on purpose.
pub(super) fn slot_line_of(cut: &Cut, at: (f64, f64)) -> u64 {
    let (most, fewest) = cut.curves();
    cut.bounds(at).map_or(0, |b| {
        cut_line_shade(most, fewest, b.width(), b.height(), cut.outline_l1())
    })
}

/// Runs `f` with the closer price switched off, and on again after it, also when it panics.
pub(super) fn without_the_closer_price<T>(f: impl FnOnce() -> T) -> T {
    struct On;
    impl Drop for On {
        fn drop(&mut self) {
            SLOT_PRICE_OFF.set(false);
        }
    }
    let _on = On;
    SLOT_PRICE_OFF.set(true);
    f()
}

/// Runs `f` with no second item raised beside the slot's payer, and again with one after it, also
/// when it panics.
pub(super) fn without_sharing<T>(f: impl FnOnce() -> T) -> T {
    struct On;
    impl Drop for On {
        fn drop(&mut self) {
            SHARE_OFF.set(false);
        }
    }
    let _on = On;
    SHARE_OFF.set(true);
    f()
}

/// The prices of a box alone in one view, its outline included, worked out beside the plan.
#[derive(Clone, Copy, Debug)]
struct Prices {
    whole: PathCost,
    /// None inside the canvas, where nothing is cut.
    cut: Option<PathCost>,
    /// What that cut charges the free slot.
    slot: u64,
    /// The line that cut draws.
    line: u64,
}

impl Prices {
    /// None when the view does not show the box at Full.
    fn of(scene: &Scene, board: &Board, view: View) -> Option<Prices> {
        let (planned, ..) = fresh_plan(scene, board, view);
        let p = planned.first().filter(|p| p.item.detail == Detail::Full)?;
        let (mut prices, clip) = (PriceCache::default(), clip_of(view));
        prices.begin(Key::new(scene.generation(), view.camera.zoom, view.scale));
        let (rough, _) = every_set(p, board, view, &mut prices, &mut Culls::default());
        let fills = list_sets(p.v.geometry, List::Fill);
        let rest = total(&rough[fills.len()..]);
        let (e, at) = (board.get(p.item.id).unwrap(), anchor(p.v.origin, view));
        let (mut cut, mut slot, mut line) = (rest, rest.shade, 0_u64);
        for set in fills {
            let made = fresh_cut(set, e, p.v.origin, view);
            let cost = made.cost(at, clip);
            cut = PathCost::new(cut.bytes + cost.bytes, cut.shade.saturating_add(cost.shade));
            slot = slot.saturating_add(slot_shade_of(&made, at, clip));
            line = line.saturating_add(slot_line_of(&made, at));
        }
        let crosses = !within(item_reach(&p.v, view), clip);
        Some(Prices {
            whole: total(&rough),
            cut: crosses.then_some(cut),
            slot,
            line,
        })
    }

    /// How a box alone paints on these prices without the second one; None as an outline.
    fn before(&self) -> Option<(Route, PathCost)> {
        let pools = Pools::default();
        let fits = pools.fits(self.whole.bytes, self.whole.shade);
        let whole = fits.then_some((Route::Whole, self.whole));
        let cheap = whole.filter(|_| self.whole.shade <= SHADE_WHOLE_MAX);
        let cut = self.cut.filter(|c| pools.fits_cut(c.bytes, c.shade));
        cheap.or(cut.map(|c| (Route::Cut, c))).or(whole)
    }
}

/// A hatched square about the origin, `side` wide.
fn square(side: i32, style: FillStyle, tenths: u16) -> Shaped {
    Shaped {
        at: (-side / 2, -side / 2),
        size: (side, side),
        style,
        tenths,
    }
}

/// Boxes too large for a large window, and their seeds.
const LONE: [(i32, FillStyle, u16, u32); 6] = [
    (4000, FillStyle::CrossHatch, 10, 1),
    (4000, FillStyle::CrossHatch, 5, 9),
    (4000, FillStyle::Zigzag, 10, 23),
    (8000, FillStyle::CrossHatch, 10, 1),
    (8000, FillStyle::Hachure, 10, 5),
    (8000, FillStyle::CrossHatch, 40, 77),
];

/// The box over the canvas's middle, its corner there, and three places between.
const PANS: [(f64, f64); 5] = [
    (0.0, 0.0),
    (0.25, 0.0),
    (0.5, 0.25),
    (0.25, 0.75),
    (-9.0, -9.0),
];

/// Views of a box `side` wide in every large window and one small one: at each of `zooms`, a
/// multiple of the zoom at which it fills the canvas's width, over each of `pans`, in canvases from
/// its middle but never past its corner.
fn views(side: f64, zooms: &[f64], pans: &[(f64, f64)]) -> Vec<View> {
    let mut views = Vec::new();
    for (canvas, scale) in LARGE.into_iter().chain([(CANVAS, 2.0)]) {
        for times in zooms {
            let zoom = canvas.0 / side * times;
            let at = |pan: f64, length: f64| (pan * length / zoom).max(-side / 2.0);
            let centre = |pan: &(f64, f64)| (at(pan.0, canvas.0), at(pan.1, canvas.1));
            views.extend(pans.iter().map(|p| centred(canvas, scale, zoom, centre(p))));
        }
    }
    views
}

/// Whether the slot raised `p`, which shows the element `e`, on its cut's closer price: it charges
/// something else than the cut's first one.
pub(super) fn on_the_closer_price(p: &Planned<'_>, e: &BoardItem, view: View) -> bool {
    if p.raised.is_none() || p.route != Route::Cut {
        return false;
    }
    let first = |set| {
        let made = fresh_cut(set, e, p.v.origin, view);
        made.cost(anchor(p.v.origin, view), clip_of(view)).shade
    };
    let lines = fill_lines(p.v.geometry, p.lines.as_deref());
    let rest = total(&p.rough[lines.len()..]).shade;
    p.cost.full_shade != lines.iter().map(first).fold(rest, u64::saturating_add)
}

/// Views of the 4000 cross-hatched box, by large window, in which the first price of its cut left
/// it an outline: the zoom, and the pan from its middle in canvases.
pub(super) const LOST: [&[(f64, (f64, f64))]; 4] = [
    &[
        (0.4914, (0.0, 0.0)),
        (0.4914, (0.0, 0.25)),
        (0.5321, (0.0, 0.5)),
    ],
    &[
        (0.4191, (0.0, 0.0)),
        (0.4538, (0.25, 0.0)),
        (0.4914, (0.25, 0.25)),
        (0.5321, (0.0, 0.25)),
        (0.7, (0.0, 0.0)),
    ],
    &[
        (0.6239, (0.0, 0.0)),
        (0.6756, (0.0, 0.25)),
        (0.7316, (0.0, 0.5)),
    ],
    &[
        (0.9289, (0.0, 0.0)),
        (1.0059, (0.0, 0.25)),
        (1.0893, (0.0, 0.5)),
    ],
];

/// `LOST` as views.
pub(super) fn lost_views() -> Vec<View> {
    let mut lost = Vec::new();
    for ((canvas, scale), views) in LARGE.into_iter().zip(LOST) {
        for &(zoom, (x, y)) in views {
            let centre = (x * canvas.0 / zoom, y * canvas.1 / zoom);
            lost.push(centred(canvas, scale, zoom, centre));
        }
    }
    lost
}

#[test]
fn a_box_alone_keeps_its_hatching_where_the_first_price_refused_it() {
    let board = cross_hatched_boxes(1, 4000);
    let scene = Scene::build(&board, &MEASURE);
    let mut seen = Seen::default();
    for view in lost_views() {
        let at = format!(
            "{:?} x{} zoom {}",
            view.viewport, view.scale, view.camera.zoom
        );
        let prices = Prices::of(&scene, &board, view).unwrap();
        assert_eq!(prices.before(), None, "{at}: {prices:?}");
        let (planned, own, mut cuts) = fresh_plan(&scene, &board, view);
        let p = &planned[0];
        assert_eq!(
            (p.grant.detail, p.route),
            (Detail::Full, Route::Cut),
            "{at}"
        );
        assert!(whole(&p.cost, &p.grant), "{at}: no budget notice");
        let paid = PathCost::new(p.cost.full, p.cost.full_shade);
        assert_eq!(
            paid,
            PathCost::new(prices.cut.unwrap().bytes, prices.slot),
            "{at}"
        );
        // It paints that cut, and what GPUI makes of the box is within what it paid.
        let e = board.get(p.item.id).unwrap();
        let curves = painted(
            p,
            &board,
            view,
            &own,
            &mut OutlineCache::default(),
            &mut cuts,
        );
        let set = &p.v.geometry.rough[0];
        let cut = fresh_cut(set, e, p.v.origin, view);
        let want = cut.place(anchor(p.v.origin, view), (0.0, 34.0)).unwrap();
        assert!(curves[0] == curves_of(&want), "{at}: another cut");
        let mut held = OutlineCache::default();
        let real = p.sets().enumerate().map(|(i, set)| {
            let culls = own.culls();
            let path = set_path(&mut held, &mut cuts, p, culls, i, set, e, view, (0.0, 0.0));
            path.map_or((0, 0.0), |path| bin(path, view))
        });
        let real = real.fold((0, 0.0), |sum, one| (sum.0 + one.0, sum.1 + one.1));
        assert!(
            real.0 <= paid.bytes && real.1 <= paid.shade as f64,
            "{at}: {real:?}"
        );
        seen.check(&at, &scene, &board, view);
    }
    assert_eq!(seen.closer, lost_views().len(), "{seen:?}");
}

/// An 8000 box over the middle of a large window whose cut draws too much line for the slot, though
/// its closer price and its bytes would fit.
pub(super) fn too_much_line() -> (Board, View) {
    let view = centred((2560.0, 1406.0), 2.0, 0.53, (0.0, 0.0));
    (cross_hatched_boxes(1, 8000), view)
}

#[test]
fn a_cut_that_draws_too_much_line_leaves_the_box_its_outline() {
    let (board, view) = too_much_line();
    let scene = Scene::build(&board, &MEASURE);
    let prices = Prices::of(&scene, &board, view).unwrap();
    assert_eq!(prices.before(), None, "{prices:?}");
    assert!(prices.cut.unwrap().bytes <= PATH_BYTES_MAX, "{prices:?}");
    assert!(prices.slot <= SHADE_SLOT_CUT_MAX, "{prices:?}");
    assert!(prices.line > SHADE_SLOT_LINE_MAX, "{prices:?}");
    let (planned, ..) = fresh_plan(&scene, &board, view);
    assert_eq!(planned[0].grant.detail, Detail::Simple);
    let frame = Seen::default().check("too much line", &scene, &board, view);
    assert_eq!(frame.want.slot, None);
}

/// Far in on a large box's corner its outline alone is priced over the second limit. The cut there
/// is granted on the first price, so that limit does not reach it.
#[test]
fn a_cut_granted_on_the_first_price_keeps_its_route_and_price() {
    let board = cross_hatched_boxes(1, 8000);
    let scene = Scene::build(&board, &MEASURE);
    let view = centred((2560.0, 1406.0), 2.0, Camera::MAX_ZOOM, (-4000.0, -4000.0));
    let prices = Prices::of(&scene, &board, view).unwrap();
    let cut = prices.cut.unwrap();
    assert!(prices.slot > SHADE_SLOT_CUT_MAX, "{prices:?}");
    assert_eq!(prices.before(), Some((Route::Cut, cut)), "{prices:?}");
    let (planned, ..) = fresh_plan(&scene, &board, view);
    let p = &planned[0];
    assert_eq!((p.grant.detail, p.route), (Detail::Full, Route::Cut));
    assert_eq!(PathCost::new(p.cost.full, p.cost.full_shade), cut);
}

/// How the views of the lone boxes came out.
#[derive(Debug, Default)]
struct Kept {
    same: usize,
    regained: usize,
    past_the_limit: usize,
    past_the_line: usize,
    past_the_bytes: usize,
}

/// Holds the plan of every box of `LONE` to what the two prices say: as it was where the first one
/// grants the fill, else cut if the second does, the line it draws is within its limit and its
/// bytes, priced as ever, fit.
fn kept(zooms: &[f64], pans: &[(f64, f64)]) -> Kept {
    let mut kept = Kept::default();
    for (side, style, tenths, seed) in LONE {
        let board = square(side, style, tenths).board(seed);
        let scene = Scene::build(&board, &MEASURE);
        let views = views(f64::from(side), zooms, pans);
        let found = on_every_core(&views, |&view| {
            let prices = Prices::of(&scene, &board, view)?;
            let (planned, ..) = fresh_plan(&scene, &board, view);
            let p = &planned[0];
            let full = p.grant.detail == Detail::Full;
            let got = full.then_some((p.route, PathCost::new(p.cost.full, p.cost.full_shade)));
            Some((view, prices, got))
        });
        for (view, prices, got) in found.into_iter().flatten() {
            let name = format!("{side} {style:?} {tenths}: {view:?}, {prices:?}");
            if let Some(before) = prices.before() {
                assert_eq!(got, Some(before), "{name}");
                kept.same += 1;
                continue;
            }
            // Inside the canvas nothing is cut.
            let Some(cut) = prices.cut else {
                assert_eq!(got, None, "{name}");
                continue;
            };
            let fits = (
                cut.bytes <= PATH_BYTES_MAX,
                prices.slot <= SHADE_SLOT_CUT_MAX,
                prices.line <= SHADE_SLOT_LINE_MAX,
            );
            let form = (Route::Cut, PathCost::new(cut.bytes, prices.slot));
            let want = (fits == (true, true, true)).then_some(form);
            assert_eq!(got, want, "{name}");
            match fits {
                (true, true, true) => kept.regained += 1,
                (true, true, false) => kept.past_the_line += 1,
                (true, false, _) => kept.past_the_limit += 1,
                (false, ..) => kept.past_the_bytes += 1,
            }
        }
    }
    println!("PERF {kept:?}");
    kept
}

#[test]
fn a_box_alone_keeps_every_grant_it_had_and_gains_only_what_the_new_limits_allow() {
    let kept = kept(&[0.8, 1.1, 1.3, 1.6, 2.4, 6.0], &PANS);
    assert!(kept.same > 100 && kept.regained > 20, "{kept:?}");
    assert!(
        kept.past_the_bytes > 0 && kept.past_the_line > 0,
        "{kept:?}"
    );
}

#[test]
#[ignore = "the full sweep of the sample above; run in release"]
fn a_box_alone_keeps_every_grant_it_had_everywhere() {
    let zooms: Vec<f64> = (0..110).map(|n| 0.5 * 1.03_f64.powi(n)).collect();
    let kept = kept(&zooms, &PANS);
    assert!(kept.past_the_limit > 0, "{kept:?}");
}
