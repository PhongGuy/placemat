//! Boards that reach every way a frame can hand out its slot, and the views worth pinning.

use placemat_core::board::{Boxed, Dash, Fill, Kind};

use super::hatch_cut::{CANVAS, Shaped, at_notch, centred, on_every_core, painted};
use super::replay::{Checked, Seen, TALL, with};
use super::*;

pub(super) const CROSS: Option<FillStyle> = Some(FillStyle::CrossHatch);
pub(super) const HACHURE: Option<FillStyle> = Some(FillStyle::Hachure);
const SOLID: Option<FillStyle> = Some(FillStyle::Solid);

/// A rect with a stroke of `tenths`, an outline when `style` is None.
pub(super) fn boxed(
    id: &str,
    at: (i32, i32),
    size: (i32, i32),
    style: Option<FillStyle>,
    tenths: u16,
) -> BoardItem {
    let shaped = Shaped {
        at,
        size,
        style: style.unwrap_or(FillStyle::Solid),
        tenths,
    };
    let mut e = shaped.item(id);
    if let (None, Kind::Rect(b)) = (style, &mut e.kind) {
        b.fill = Fill::None;
    }
    e
}

/// The 4000 box about the origin: the background of every board here.
pub(super) fn background(style: FillStyle, dash: Dash, tenths: u16) -> Board {
    let mut e = boxed("c", (-2000, -2000), (4000, 4000), Some(style), tenths);
    e.stroke.dash = dash;
    with(Board::new(), [e])
}

pub(super) fn cross_box() -> Board {
    background(FillStyle::CrossHatch, Dash::Solid, 10)
}

/// Six small outlines about `at`, beneath the background.
pub(super) fn six(at: (i32, i32)) -> impl Iterator<Item = BoardItem> {
    let place = move |i| (at.0 - 30 + 8 * i, at.1 - 20 + 5 * i);
    (0..6).map(move |i| boxed(&format!("a{i}"), place(i), (24, 16), None, 10))
}

/// Numbers that look random and are the same in every run: SplitMix64.
pub(super) struct Random(pub(super) u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// From `lo` up to but not including `hi`.
    pub(super) fn within(&mut self, lo: i32, hi: i32) -> i32 {
        let span = u64::try_from(hi - lo).unwrap();
        lo + i32::try_from(self.next() % span).unwrap()
    }

    pub(super) fn pick<T: Copy>(&mut self, of: &[T]) -> T {
        of[(self.next() % of.len() as u64) as usize]
    }
}

pub(super) const SHAPES: [fn(Boxed) -> Kind; 3] = [Kind::Rect, Kind::Ellipse, Kind::Diamond];

/// `e`, a rect, drawn as `shape` draws its body.
pub(super) fn shaped(mut e: BoardItem, shape: fn(Boxed) -> Kind) -> BoardItem {
    if let Kind::Rect(body) = e.kind {
        e.kind = shape(body);
    }
    e
}

/// One to three large hatched shapes among small ones of every fill, dash and width, some of them
/// labelled, in random paint order.
fn random_board(r: &mut Random, crowded: bool) -> Board {
    let styles = [None, SOLID, HACHURE, CROSS, Some(FillStyle::Zigzag)];
    let dashes = [Dash::Solid, Dash::Solid, Dash::Dashed, Dash::Dotted];
    let large = r.within(1, 4);
    let small = if crowded {
        r.within(400, 1200)
    } else {
        r.within(4, 80)
    };
    let mut board = Board::new();
    for i in 0..large + small {
        let id = format!("{}{i:04}", r.pick(&["a", "b", "c", "d", "e", "f"]));
        let mut e = if i < large {
            let size = (r.within(1500, 4001), r.within(1500, 4001));
            let at = (r.within(-300, 300), r.within(-300, 300));
            let at = (at.0 - size.0 / 2, at.1 - size.1 / 2);
            boxed(
                &id,
                at,
                size,
                r.pick(&styles[2..]),
                r.pick(&[10, 10, 20, 40]),
            )
        } else {
            let size = (r.within(20, 700), r.within(20, 700));
            let at = (r.within(-1900, 1300), r.within(-1900, 1300));
            boxed(&id, at, size, r.pick(&styles), r.pick(&[5, 10, 20, 40, 80]))
        };
        if let Kind::Rect(b) = &mut e.kind
            && i >= large
            && r.within(0, 3) == 0
        {
            b.label = Some("A label of some words".to_owned());
        }
        e.stroke.dash = r.pick(&dashes);
        board.insert(shaped(e, r.pick(&SHAPES))).unwrap();
    }
    board
}

/// The seed of every random board and view.
pub(super) const SEED: u64 = 470;

/// Checks `views` random views of the `n`th random board; every sixth board is crowded.
fn random(seen: &mut Seen, n: u64, views: usize) {
    let mut r = Random(SEED * 1_000_003 + n);
    let board = random_board(&mut r, n % 6 == 5);
    let scene = Scene::build(&board, &MEASURE);
    let of = Scene::build(&cross_box(), &MEASURE);
    for view in 0..views {
        let (canvas, scale) = (r.pick(&[CANVAS, TALL]), r.pick(&[1.0, 2.0]));
        let zoom = at_notch(&of, canvas, scale, r.within(0, 55)).camera.zoom;
        let centre = [0; 2].map(|_| f64::from(r.within(-2200, 2200)));
        let view_of = centred(canvas, scale, zoom, (centre[0], centre[1]));
        let name = format!("random board {n}, view {view}");
        seen.check(&name, &scene, &board, view_of);
    }
}

/// Backgrounds whose outline costs little or much, over twelve shapes and over 300 outlines.
fn over_small_shapes(seen: &mut Seen, every: usize) {
    let row = |style| {
        let place = |i| (-300 + 40 * i, -200 + 25 * i);
        (0..12).map(move |i| boxed(&format!("a{i:02}"), place(i), (260, 180), style, 10))
    };
    let tight = || {
        let place = |i| (-60 + i % 20, -40 + i / 20);
        (0..300).map(move |i| boxed(&format!("a{i:03}"), place(i), (110, 70), None, 10))
    };
    let mut boards = Vec::new();
    for (dash, tenths) in [
        (Dash::Solid, 10),
        (Dash::Dashed, 10),
        (Dash::Dotted, 10),
        (Dash::Solid, 80),
        (Dash::Dotted, 80),
    ] {
        for style in [FillStyle::Hachure, FillStyle::CrossHatch] {
            let bg = background(style, dash, tenths);
            boards.push(("over 12 outlines", with(bg.clone(), row(None))));
            boards.push(("over 12 hatched", with(bg.clone(), row(HACHURE))));
            boards.push(("over 300 outlines", with(bg, tight())));
        }
    }
    seen.sweep(&boards, every);
}

/// `above` and `below` squares strewn over what `view` shows of the cross-hatched box.
fn crowd(view: View, side: i32, style: Option<FillStyle>, above: i32, below: i32) -> Board {
    let (w, h) = (
        view.viewport.0 / view.camera.zoom,
        view.viewport.1 / view.camera.zoom,
    );
    let (o, s) = (view.camera.origin, f64::from(side));
    let strewn = (0..above + below).map(|i| {
        let along = |step: f64| (f64::from(i) * step).fract();
        let x = o.0 + 0.1 * w + along(0.618_034) * (0.8 * w - s).max(1.0);
        let y = o.1 + 0.1 * h + along(0.754_877) * (0.8 * h - s).max(1.0);
        let at = [x, y].map(|v| v.clamp(-1900.0, 1900.0 - s) as i32);
        let id = format!("{}{i:05}", if i < above { "t" } else { "a" });
        boxed(&id, (at[0], at[1]), (side, side), style, 10)
    });
    with(cross_box(), strewn)
}

/// Every `every`th of 360 crowds of 300 to 1,600 shapes about the box.
fn crowds(seen: &mut Seen, every: usize) {
    let of = Scene::build(&cross_box(), &MEASURE);
    let mut layouts = Vec::new();
    for (canvas, scale, notch) in [
        (CANVAS, 1.0, 0),
        (CANVAS, 1.0, 14),
        (CANVAS, 1.0, 52),
        (CANVAS, 2.0, 5),
        (TALL, 2.0, 7),
    ] {
        for side in [60, 150, 200, 300, 450, 700] {
            for style in [None, SOLID, HACHURE, CROSS] {
                for (above, below) in [(1500, 0), (300, 0), (100, 1500)] {
                    let view = at_notch(&of, canvas, scale, notch);
                    layouts.push((view, side, style, above, below));
                }
            }
        }
    }
    for (view, side, style, above, below) in layouts.into_iter().step_by(every) {
        let board = crowd(view, side, style, above, below);
        let scene = Scene::build(&board, &MEASURE);
        let zoom = view.camera.zoom;
        let name = format!("{above} and {below} of {side} {style:?} at {zoom}");
        seen.check(&name, &scene, &board, view);
    }
}

#[test]
fn a_frame_keeps_its_guarantees_on_random_boards() {
    let mut seen = Seen::default();
    (0..12).for_each(|n| random(&mut seen, n, 6));
    assert!(seen.first > 0 && seen.later > 0, "{seen:?}");
}

#[test]
fn a_frame_keeps_its_guarantees_over_small_shapes() {
    let mut seen = Seen::default();
    over_small_shapes(&mut seen, 73);
    assert!(seen.pool_cuts > 0 && seen.later > 0, "{seen:?}");
}

/// A cache with no room prices what crosses the canvas whole. The guarantees speak of the prices
/// as they are, so they hold there too.
#[test]
fn a_frame_keeps_its_guarantees_on_a_full_price_cache() {
    let mut seen = Seen::full_cache();
    (0..6).for_each(|n| random(&mut seen, n, 6));
    over_small_shapes(&mut seen, 211);
    seen.stacks(83);
    seen.slivers(9);
    assert!(seen.first > 0 && seen.later > 0, "{seen:?}");
}

#[test]
#[ignore = "the full sweep of the samples above; run in release"]
fn a_frame_keeps_its_guarantees_everywhere() {
    for full in [false, true] {
        let start = || {
            if full {
                Seen::full_cache()
            } else {
                Seen::default()
            }
        };
        let boards: Vec<u64> = (0..160).collect();
        on_every_core(&boards, |n| random(&mut start(), *n, 110));
        let sweeps: [fn(&mut Seen); 5] = [
            |seen| seen.fixtures(1),
            |seen| seen.stacks(1),
            |seen| seen.slivers(1),
            |seen| over_small_shapes(seen, 1),
            |seen| crowds(seen, 1),
        ];
        on_every_core(&sweeps, |sweep| sweep(&mut start()));
    }
}

fn detail_of(frame: &Checked, id: &str) -> Detail {
    frame.grants[frame.at(id).unwrap()].detail
}

/// The layout that costs the most shapes if the slot's item takes its memory before the shapes
/// beneath it have theirs. All 1,601 stay as they are, so the box keeps its outline.
#[test]
fn a_crowded_board_loses_no_shape_to_its_background() {
    let of = Scene::build(&cross_box(), &MEASURE);
    let view = at_notch(&of, CANVAS, 2.0, 5);
    let board = crowd(view, 150, SOLID, 100, 1500);
    let frame = Seen::default().check("crowd", &Scene::build(&board, &MEASURE), &board, view);
    assert_eq!((frame.grants.len(), frame.slot), (1601, None));
    let dots = frame.grants.iter().filter(|g| g.detail == Detail::Dot);
    assert_eq!(dots.count(), 0);
    assert_eq!(detail_of(&frame, "c"), Detail::Simple);
}

#[test]
fn the_box_is_hatched_while_everything_fits_the_memory_and_outlined_past_it() {
    let of = Scene::build(&cross_box(), &MEASURE);
    let view = at_notch(&of, CANVAS, 1.0, 0);
    for (count, want) in [(144, Detail::Full), (145, Detail::Simple)] {
        let below = (0..count).map(|i| {
            let at = [0.618_034, 0.754_877].map(|step| (f64::from(i) * step).fract() * 3650.0);
            let at = (at[0] as i32 - 1900, at[1] as i32 - 1900);
            boxed(&format!("a{i:03}"), at, (150, 150), HACHURE, 10)
        });
        let board = with(
            with(cross_box(), below),
            [boxed("t", (-100, -100), (200, 200), None, 10)],
        );
        let frame = Seen::default().check("memory", &Scene::build(&board, &MEASURE), &board, view);
        assert_eq!(detail_of(&frame, "c"), want, "over {count} shapes");
        let small = frame.grants.iter().filter(|g| g.detail == Detail::Full);
        assert_eq!(
            small.count(),
            count as usize + 1 + usize::from(want == Detail::Full)
        );
    }
}

/// The box's own cut nearly fills the pool here, so the slot pays it and the pool keeps enough.
#[test]
fn a_first_cut_that_nearly_fills_the_pool_leaves_the_outlines_beneath_it() {
    let board = with(cross_box(), six((0, 0)));
    let scene = Scene::build(&board, &MEASURE);
    let of = Scene::build(&cross_box(), &MEASURE);
    let mut seen = Seen::default();
    let frame = seen.check("notch 42", &scene, &board, at_notch(&of, CANVAS, 2.0, 42));
    assert_eq!((frame.slot, seen.reserve), (Some((0, true)), 1));
    assert!(
        frame.grants.iter().all(|g| g.detail == Detail::Full),
        "{:?}",
        frame.grants
    );
}

/// Painted whole and off the edge, the box fits the pool and leaves it almost nothing: the shapes
/// beneath may be dots, as they are without a slot.
#[test]
fn a_box_the_pool_pays_whole_leaves_what_it_would_without_a_slot() {
    let of = Scene::build(&cross_box(), &MEASURE);
    let zoom = at_notch(&of, CANVAS, 1.0, 0).camera.zoom * 1.01_f64.powi(30);
    let view = centred(
        CANVAS,
        1.0,
        zoom,
        (2000.0 + 0.7 * CANVAS.0 / 2.0 / zoom + 0.37, 2000.61),
    );
    let side = (200.0 / zoom) as i32;
    let below = (0..6).map(|i| {
        let at = (1500 - side / 2 + i, 1190 - side / 3 + i);
        boxed(&format!("a{i}"), at, (side, side * 2 / 3), None, 10)
    });
    let board = with(cross_box(), below);
    let frame = Seen::default().check(
        "nearly spent",
        &Scene::build(&board, &MEASURE),
        &board,
        view,
    );
    assert_eq!((detail_of(&frame, "c"), frame.slot), (Detail::Full, None));
    let left = frame.no_slot.pass[0].left.shade;
    assert!(left < 100_000, "zoom {zoom}: {left} left");
    // `check` holds every item to the frame without a slot.
    assert!(frame.grants.iter().any(|g| g.detail == Detail::Dot));
}

/// Zoomed in past the box's edges its rough outline costs nothing and its simple one far more
/// than a spent pool holds. The slot still hatches it, and the pool is not charged.
#[test]
fn a_box_whose_outline_the_pool_cannot_hold_is_hatched_from_the_slot() {
    let of = Scene::build(&cross_box(), &MEASURE);
    let view = at_notch(&of, CANVAS, 2.0, 40);
    let top = (0..9).map(|i| boxed(&format!("t{i}"), (-60 + 3 * i, -40), (120, 80), HACHURE, 10));
    let board = with(cross_box(), top);
    let frame = Seen::default().check("spent", &Scene::build(&board, &MEASURE), &board, view);
    let at = frame.at("c").unwrap();
    let (was, asked) = (&frame.no_slot.pass[at], &frame.items[at]);
    let left = frame.no_slot.pass[at - 1].left.shade;
    assert!(
        asked.rest.1 <= left && left < asked.simple.1,
        "{asked:?}, {left} left"
    );
    assert_eq!((was.looked, was.detail), (true, Detail::Dot));
    assert_eq!(
        (frame.slot, frame.grants[at].detail),
        (Some((at, false)), Detail::Full)
    );
}

/// A raised box paints its cut as it does with nothing on top, whether the scene holds its fill or
/// the planner built it.
#[test]
fn a_raised_box_paints_the_curves_it_paints_alone() {
    let (alone, top) = (cross_box(), boxed("t", (-100, -100), (200, 200), None, 10));
    let under = with(alone.clone(), [top]);
    let of = Scene::build(&alone, &MEASURE);
    let paint = |scene: &Scene, board: &Board, view: View| {
        let (mut prices, mut cuts) = (PriceCache::default(), CutStore::default());
        let (mut fills, hidden) = (FillStore::default(), BTreeSet::new());
        let planned = super::super::plan(
            scene,
            board,
            view,
            None,
            &hidden,
            &mut prices,
            &mut fills,
            &mut cuts,
        );
        let p = planned.iter().find(|p| p.item.id.as_str() == "c").unwrap();
        assert_eq!(p.grant.detail, Detail::Full);
        let mut held = OutlineCache::default();
        let curves = painted(p, board, view, &prices, &mut held, &mut cuts);
        (p.raised.is_some(), p.route, curves)
    };
    for (notch, route) in [(0, Route::Whole), (15, Route::Cut)] {
        let view = at_notch(&of, CANVAS, 2.0, notch);
        let (raised, on, want) = paint(&of, &alone, view);
        assert_eq!((raised, on), (false, route));
        for scene in [
            Scene::build(&under, &MEASURE),
            Scene::outline(&under, &MEASURE),
        ] {
            let (raised, on, got) = paint(&scene, &under, view);
            assert_eq!((raised, on), (true, route), "notch {notch}");
            assert!(got == want, "notch {notch}: other curves");
        }
    }
}
