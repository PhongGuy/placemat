//! A second large shape hatched beside the one the free slot pays for.

use super::hatch_cut::{Shaped, anchor, centred, fresh_cut, fresh_plan, on_every_core, painted};
use super::replay::{Checked, Seen, with};
use super::slot::boxed;
use super::slot_price::without_sharing;
use super::*;
use crate::viewer::budget::{SHADE_SLOT_CUT_MAX, SHARE_BYTES_MAX};

/// A canvas and its device scale.
type Window = ((f64, f64), f64);

pub(super) const WINDOWS: [Window; 6] = [
    ((1280.0, 766.0), 1.0),
    ((1280.0, 766.0), 2.0),
    ((1920.0, 1046.0), 1.0),
    ((1920.0, 1046.0), 2.0),
    ((2560.0, 1406.0), 1.0),
    ((2560.0, 1406.0), 2.0),
];

/// Where a view's middle is, in canvases from the boards' own.
pub(super) const PLACES: [(f64, f64); 4] = [(0.0, 0.0), (0.25, 0.1), (0.5, 0.5), (-0.4, 0.3)];

/// The view of `window` at `zoom` whose middle is `place` canvases from the origin.
pub(super) fn placed((canvas, scale): Window, zoom: f64, place: (f64, f64)) -> View {
    let centre = (place.0 * canvas.0 / zoom, place.1 * canvas.1 / zoom);
    centred(canvas, scale, zoom, centre)
}

/// A square `side` wide about `at`.
type Square = (i32, (i32, i32), FillStyle);

/// Squares of stroke 1, the lowest first, named `s0` and so on and drawn with the seeds 1, 8, 15.
fn squares(of: &[Square]) -> Board {
    let item = |(i, &(side, at, style)): (usize, &Square)| {
        let shaped = Shaped {
            at: (at.0 - side / 2, at.1 - side / 2),
            size: (side, side),
            style,
            tenths: 10,
        };
        let mut e = shaped.item(&format!("s{i}"));
        e.seed = placemat_core::board::Seed::new(1 + 7 * i as u32).unwrap();
        e
    };
    with(Board::new(), of.iter().enumerate().map(item))
}

/// The boards of the counts. The first five are of large boxes that overlap.
pub(super) fn boards() -> Vec<(&'static str, Board)> {
    let (x, h) = (FillStyle::CrossHatch, FillStyle::Hachure);
    let mid = (0, 0);
    let row = |style| [-1300, 0, 1300].map(|left| (1200, (left, 0), style));
    let six = [-350, 350].into_iter();
    let six = six.flat_map(|top| [-700, 0, 700].map(|left| (600, (left, top), x)));
    let six: Vec<Square> = six.collect();
    vec![
        ("two-4000", squares(&[(4000, mid, x); 2])),
        (
            "4000-under-1500",
            squares(&[(4000, mid, x), (1500, mid, x)]),
        ),
        (
            "4000-under-2500",
            squares(&[(4000, mid, x), (2500, (900, 500), x)]),
        ),
        ("two-4000-hachure", squares(&[(4000, mid, h); 2])),
        (
            "8000-under-4000",
            squares(&[(8000, mid, x), (4000, mid, x)]),
        ),
        (
            "two-2000-beside",
            squares(&[(2000, (-1050, 0), x), (2000, (1050, 0), x)]),
        ),
        ("three-1200-beside", squares(&row(x))),
        ("three-1200-hachure", squares(&row(h))),
        ("six-600", squares(&six)),
        (
            "4000-under-two-1500",
            squares(&[(4000, mid, h), (1500, (-900, 0), h), (1500, (900, 0), h)]),
        ),
        ("ten-4000", squares(&[(4000, mid, x); 10])),
    ]
}

/// The board of that name.
pub(super) fn board(name: &str) -> Board {
    let found = boards().into_iter().find(|(n, _)| *n == name);
    found.unwrap().1
}

/// Large boxes over one another at views in which only one of them was hatched: the board, the
/// canvas's place in `WINDOWS`, the zoom and the place.
const TOGETHER: [(&str, usize, f64, (f64, f64)); 5] = [
    ("two-4000", 0, 0.50338, (0.0, 0.0)),
    ("two-4000", 3, 0.63412, (0.5, 0.5)),
    ("8000-under-4000", 1, 1.47853, (0.25, 0.1)),
    ("8000-under-4000", 3, 0.58715, (-0.4, 0.3)),
    ("4000-under-2500", 5, 9.37565, (0.0, 0.0)),
];

/// `TOGETHER` as boards and views.
pub(super) fn together() -> impl Iterator<Item = (&'static str, Board, View)> {
    let views = TOGETHER.into_iter();
    views.map(|(name, window, zoom, at)| (name, board(name), placed(WINDOWS[window], zoom, at)))
}

/// Whether `p` was raised beside the slot's payer.
pub(super) fn is_shared(p: &Planned<'_>) -> bool {
    p.raised.is_some_and(|r| r.left.shared)
}

#[test]
fn two_large_boxes_are_hatched_together() {
    for (name, board, view) in together() {
        let at = format!("{name} {view:?}");
        let scene = Scene::build(&board, &MEASURE);
        let (planned, own, mut cuts) = fresh_plan(&scene, &board, view);
        let before = without_sharing(|| fresh_plan(&scene, &board, view).0);
        let hatched = |planned: &[Planned<'_>]| {
            let full = planned.iter().filter(|p| p.grant.detail == Detail::Full);
            full.count()
        };
        assert_eq!((hatched(&before), hatched(&planned)), (1, 2), "{at}");
        assert_eq!(planned.iter().filter(|p| is_shared(p)).count(), 1, "{at}");
        let (mut e1, mut bytes) = (0.0, 0);
        for p in &planned {
            assert_eq!(p.route, Route::Cut, "{at} {}", p.item.id);
            assert!(whole(&p.cost, &p.grant), "{at}: no budget notice");
            // It paints its own cut, and what GPUI makes of the box is within what it was priced.
            let (e, culls) = (board.get(p.item.id).unwrap(), own.culls());
            let mut held = OutlineCache::default();
            let curves = painted(p, &board, view, &own, &mut held, &mut cuts);
            let set = &p.v.geometry.rough[0];
            let cut = fresh_cut(set, e, p.v.origin, view);
            let want = cut.place(anchor(p.v.origin, view), (0.0, 34.0)).unwrap();
            assert!(curves[0] == curves_of(&want), "{at}: another cut");
            let mut held = OutlineCache::default();
            for (i, set) in p.sets().enumerate() {
                let path = set_path(&mut held, &mut cuts, p, culls, i, set, e, view, (0.0, 0.0));
                let (b, e) = path.map_or((0, 0.0), |path| bin(path, view));
                (bytes, e1) = (bytes + b, e1 + e);
            }
        }
        assert!(bytes <= SHARE_BYTES_MAX, "{at}: {bytes} bytes");
        assert!(e1 <= SHADE_SLOT_CUT_MAX as f64, "{at}: {e1} evaluations");
    }
}

/// Held to the rule in `view`, the upper of the two large boxes of `board` has the slot and the lower
/// one is not hatched, for one reason only: `why`, its place in `Seen::apart`.
fn assert_apart(name: &str, board: &Board, view: View, why: usize) -> Checked {
    let mut seen = Seen::default();
    let frame = seen.check(name, &Scene::build(board, &MEASURE), board, view);
    assert_eq!((frame.slot, frame.want.shared), (Some((0, true)), None));
    assert_eq!(frame.want.refused, Some(1), "{name}: the lower one's cut");
    assert_ne!(frame.grants[1].detail, Detail::Full, "{name}");
    let mut apart = [0; 4];
    apart[why] = 1;
    assert_eq!(seen.apart, apart, "{name}");
    frame
}

#[test]
fn a_box_is_not_hatched_beside_a_payer_that_is_not_cut_or_past_a_limit() {
    // Past the line of the two, their shade and the frame's bytes.
    for (why, name, window, zoom, at) in [
        (1, "two-4000", 5, 0.73964, (0.25, 0.1)),
        (1, "8000-under-4000", 5, 1.17371, (0.25, 0.1)),
        (2, "two-4000", 5, 0.3996, (-0.4, 0.3)),
        (3, "two-4000", 1, 0.31722, (0.25, 0.1)),
        (3, "8000-under-4000", 4, 0.86271, (0.0, 0.0)),
    ] {
        let view = placed(WINDOWS[window], zoom, at);
        let frame = assert_apart(name, &board(name), view, why);
        assert!(frame.want.steps[0].cut, "{name}");
    }
    // A cut payer whose corner in mid canvas has its outline take nearly all the shade there is.
    let view = centred(WINDOWS[5].0, 2.0, 17.0, (-2000.0, -2000.0));
    let frame = assert_apart("corner", &board("8000-under-4000"), view, 2);
    assert!(frame.want.steps[0].cut);
    // A payer that paints whole.
    let view = placed(WINDOWS[3], 0.58715, (0.0, 0.0));
    let frame = assert_apart("whole", &board("4000-under-2500"), view, 0);
    let top = frame.want.steps[0];
    assert_eq!((top.detail, top.cut), (Detail::Full, false));
    // One without a fill, whose corner charges more than the pool holds.
    let mut upper = boxed("s1", (-2000, -2000), (4000, 4000), None, 10);
    upper.seed = placemat_core::board::Seed::new(8).unwrap();
    let lower = squares(&[(8000, (0, 0), FillStyle::CrossHatch)]);
    let view = centred(WINDOWS[1].0, 2.0, 3.0, (-2000.0, -2000.0));
    let frame = assert_apart("no fill", &with(lower, [upper]), view, 0);
    assert!(frame.want.steps[0].paid.1 > SHADE_MAX);
}

#[test]
fn a_third_large_box_stays_as_it_is_beneath_two_hatched_ones() {
    let boxes = squares(&[(4000, (0, 0), FillStyle::CrossHatch); 3]);
    let (_, _, zoom, at) = TOGETHER[1];
    let view = placed(WINDOWS[3], zoom, at);
    let mut seen = Seen::default();
    let frame = seen.check("three", &Scene::build(&boxes, &MEASURE), &boxes, view);
    assert_eq!((frame.slot, frame.want.shared), (Some((0, true)), Some(1)));
    let details = [0, 1, 2].map(|at| frame.grants[at].detail);
    assert_eq!(details, [Detail::Full, Detail::Full, Detail::Simple]);
    assert_eq!(frame.want.steps[2], frame.alone.steps[2]);
}

/// Every `every`th view of the counts at zooms 8% apart, held to the rule.
fn sweep(every: usize) -> Seen {
    let mut views = Vec::new();
    for at in 0..boards().len() {
        for window in WINDOWS {
            for step in 0..75 {
                let zoom = 0.1 * 1.08_f64.powi(step);
                views.extend(PLACES.map(|place| (at, placed(window, zoom, place))));
            }
        }
    }
    let boards = boards();
    let scenes: Vec<Scene> = boards
        .iter()
        .map(|(_, board)| Scene::build(board, &MEASURE))
        .collect();
    let views: Vec<_> = views.into_iter().step_by(every).collect();
    let each = on_every_core(&views, |&(at, view)| {
        let (mut seen, (name, board)) = (Seen::default(), &boards[at]);
        let name = format!("{name} {view:?}");
        seen.check(&name, &scenes[at], board, view);
        seen
    });
    let mut all = Seen::default();
    for seen in each {
        all.shared += seen.shared;
        (0..4).for_each(|kind| all.apart[kind] += seen.apart[kind]);
    }
    all
}

#[test]
fn a_frame_keeps_its_guarantees_with_two_large_shapes() {
    let seen = sweep(41);
    // The shade alone turns so few views back that the sample may miss them.
    let [not_cut, line, _, bytes] = seen.apart;
    assert!(seen.shared > 50 && not_cut > 0, "{seen:?}");
    assert!(line > 0 && bytes > 0, "{seen:?}");
}

#[test]
#[ignore = "the full sweep of the sample above; run in release"]
fn a_frame_keeps_its_guarantees_with_two_large_shapes_everywhere() {
    println!("PERF {:?}", sweep(1));
}
