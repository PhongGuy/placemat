//! The promise the slot was built for: a 4000-unit cross-hatched box of stroke width 1 keeps its
//! hatching at every zoom with one shape on top, and small outlines beneath it still paint.

use placemat_core::board::Seed;

use super::hatch_cut::{CANVAS, at_notch, centred, on_every_core, panned};
use super::replay::{Seen, rank, windows, with};
use super::slot::{CROSS, HACHURE, Random, SEED, SHAPES, boxed, cross_box, shaped, six};
use super::*;

/// One shape about `at` over the box and the six outlines beneath it.
#[derive(Clone, Copy, Debug)]
struct Top {
    /// An index into `SHAPES`: rect, ellipse, diamond.
    shape: usize,
    style: Option<FillStyle>,
    at: (i32, i32),
    size: (i32, i32),
    /// What both it and the box are drawn with.
    seed: u32,
}

/// How far past the canvas an edge of the box still counts as on it, world units: the drawn edge
/// wobbles about the nominal one.
const RIM: f64 = 20.0;

impl Top {
    fn board(self) -> Board {
        let at = (self.at.0 - self.size.0 / 2, self.at.1 - self.size.1 / 2);
        let top = shaped(
            boxed("t", at, self.size, self.style, 10),
            SHAPES[self.shape],
        );
        let mut both: Vec<BoardItem> = cross_box().elements().cloned().chain([top]).collect();
        both.iter_mut()
            .for_each(|e| e.seed = Seed::new(self.seed).unwrap());
        with(with(Board::new(), both), six(self.at))
    }

    /// Its longer side.
    fn side(self) -> f64 {
        f64::from(self.size.0.max(self.size.1))
    }

    /// Whether it is a shape, and in `view` a size, that the promise speaks of.
    fn within_bound(self, view: View) -> bool {
        let (zoom, canvas) = (view.camera.zoom, view.viewport);
        let shown = |lo: (f64, f64), hi: (f64, f64), by: f64| {
            let (a, b) = (view.camera.to_screen(lo), view.camera.to_screen(hi));
            a.0 >= by && a.1 >= by && b.0 <= canvas.0 - by && b.1 <= canvas.1 - by
        };
        let (x, y) = (f64::from(self.at.0), f64::from(self.at.1));
        let (w, h) = (f64::from(self.size.0) / 2.0, f64::from(self.size.1) / 2.0);
        let wholly = shown((x - w, y - h), (x + w, y + h), 0.0);
        let most = if wholly { 2.0 / 3.0 } else { 0.5 };
        let small = self.side() <= 1000.0 && self.side() * zoom <= most * canvas.1;
        let outlined_rect = self.shape == 0 && self.style.is_none();
        outlined_rect || small
    }

    /// Whether the box is promised its hatching in `view`.
    fn promised(self, view: View) -> bool {
        self.within_bound(view) && !rim_too_near(view)
    }
}

/// Whether an edge of the box shows at a zoom past the one the promise holds to there.
fn rim_too_near(view: View) -> bool {
    let deep = if view.scale > 1.0 { 2.0 } else { 4.0 };
    view.camera.zoom > deep && rim_shows(view)
}

/// Whether an edge of the box is on the canvas or within `RIM` of it.
fn rim_shows(view: View) -> bool {
    let (lo, hi) = (-2000.0 + RIM, 2000.0 - RIM);
    let (a, b) = (
        view.camera.to_screen((lo, lo)),
        view.camera.to_screen((hi, hi)),
    );
    a.0 > 0.0 || a.1 > 0.0 || b.0 < view.viewport.0 || b.1 < view.viewport.1
}

/// Views judged, those promised, and the hatchings lost outside the promise. `rim` counts those
/// of them under a shape within the bound, lost to the edge of the box alone.
#[derive(Clone, Copy, Debug, Default)]
struct Judged {
    views: usize,
    promised: usize,
    lost: usize,
    rim: usize,
}

/// Checks one view against the promise. Inside it only memory explains a box without hatching or
/// a dot beneath; outside it the replay must name what took the hatching.
fn judge(seen: &mut Seen, top: Top, scene: &Scene, board: &Board, view: View) -> Judged {
    let zoom = view.camera.zoom;
    let name = format!(
        "{top:?} x{} zoom {zoom} from {:?}",
        view.scale, view.camera.origin
    );
    let frame = seen.check(&name, scene, board, view);
    let Some(at) = frame.at("c") else {
        return Judged::default();
    };
    if frame.items[at].natural != Detail::Full {
        return Judged::default();
    }
    let promised = top.promised(view);
    // Memory is to blame only for what an unlimited frame would paint.
    let whole: u64 = frame.unlimited.steps.iter().map(|s| s.paid.0).sum();
    let memory = |at: usize, least| {
        whole > PATH_BYTES_MAX && rank(frame.unlimited.steps[at].detail) >= rank(least)
    };
    let lost = frame.grants[at].detail != Detail::Full;
    let before = at.checked_sub(1).map(|i| frame.want.pass[i].left);
    let mut rim = false;
    if lost && !memory(at, Detail::Full) {
        let asked = frame.items[at];
        assert!(!promised, "{name}: lost, {asked:?}, {before:?}");
        // A shape above took the slot, or its refused cut ended cutting, or the shapes above left
        // the pool less than the box's outline charges, so that its fill was never looked at.
        let taken = frame.slot.is_some_and(|(s, _)| s < at);
        let ended = before.is_some_and(|left| !left.cutting);
        let unlooked =
            !frame.want.pass[at].looked && before.is_some_and(|left| asked.rest.1 > left.shade);
        // Under a shape within the bound, the edge took the hatching, and only that way.
        rim = top.within_bound(view) && rim_too_near(view);
        assert!(
            unlooked || !rim && (taken || ended),
            "{name}: unexplained, {asked:?}, {before:?}"
        );
    }
    // The first known limit: a box off the edge that the pool pays whole can leave it nothing.
    let spent = frame.want.steps[at];
    let spent = spent.detail == Detail::Full
        && !spent.cut
        && frame.items[at].cut.is_some()
        && frame.slot.is_none_or(|(s, _)| s != at);
    for (i, id) in frame
        .ids
        .iter()
        .enumerate()
        .filter(|(_, id)| id.starts_with('a'))
    {
        let dot = frame.items[i].natural != Detail::Dot && frame.grants[i].detail == Detail::Dot;
        let as_ever = spent && frame.no_slot.steps[i].detail == Detail::Dot;
        assert!(
            !dot || !promised || memory(i, Detail::Simple) || as_ever,
            "{name}: {id}"
        );
    }
    Judged {
        views: 1,
        promised: usize::from(promised),
        lost: usize::from(lost),
        rim: usize::from(rim),
    }
}

const STYLES: [Option<FillStyle>; 4] = [None, HACHURE, CROSS, Some(FillStyle::Zigzag)];

/// `side` as the longer side of 1:1, 2:1, 1:2, 4:1 and 1:4.
fn aspect(side: i32, n: usize) -> (i32, i32) {
    let by = [1, 2, 2, 4, 4][n % 5];
    if n % 5 % 2 == 1 {
        (side, side / by)
    } else {
        (side / by, side)
    }
}

/// Every kind of top.
fn kinds() -> impl Iterator<Item = (usize, Option<FillStyle>)> {
    (0..SHAPES.len()).flat_map(|shape| STYLES.map(|style| (shape, style)))
}

fn sum(judged: impl IntoIterator<Item = Judged>) -> Judged {
    let add = |a: Judged, b: Judged| Judged {
        views: a.views + b.views,
        promised: a.promised + b.promised,
        lost: a.lost + b.lost,
        rim: a.rim + b.rim,
    };
    judged.into_iter().fold(Judged::default(), add)
}

/// Every kind of top on the box's middle, in every window, centred and panned: each `every`th of
/// its wheel notches and of its 1% steps from 0.55 to 0.85 of the canvas height.
fn centred_tops(sides: &[i32], every: usize) -> Judged {
    let mut tops = Vec::new();
    for (shape, style) in kinds() {
        for (n, side) in sides
            .iter()
            .flat_map(|side| (0..5).map(move |n| (n, *side)))
        {
            let (at, size) = ((0, 0), aspect(side, n));
            tops.push((
                tops.len(),
                Top {
                    shape,
                    style,
                    at,
                    size,
                    seed: 1,
                },
            ));
        }
    }
    let of = Scene::build(&cross_box(), &MEASURE);
    sum(on_every_core(&tops, |(n, top)| {
        let (mut seen, board) = (Seen::default(), top.board());
        let scene = Scene::build(&board, &MEASURE);
        let mut views = Vec::new();
        for (canvas, scale) in windows() {
            let notches = (0..=54).map(|n| at_notch(&of, canvas, scale, n).camera.zoom);
            let share = |k| 0.55 * 1.01_f64.powi(k) * canvas.1 / top.side();
            for zoom in notches.chain((0..=44).map(share)) {
                let view = centred(canvas, scale, zoom, (0.0, 0.0));
                views.extend([view, panned(view, 311.3, 127.7)]);
            }
        }
        // Each top starts at another view, so that a thinned sweep still meets every zoom.
        let views = views.into_iter().skip(n % every).step_by(every);
        sum(views.map(|view| judge(&mut seen, *top, &scene, &board, view)))
    }))
}

/// `boards` tops of random size and place, a third of them near the box's edge, each in `views`
/// views: wholly on the canvas or partly off it, most of them near the size bound.
fn random_tops(boards: usize, views: usize) -> Judged {
    let kinds: Vec<_> = kinds().collect();
    let boards: Vec<usize> = (0..boards).collect();
    sum(on_every_core(&boards, |n| {
        let mut r = Random(SEED * 2_000_003 + *n as u64);
        let (shape, style) = kinds[n % kinds.len()];
        let outlined_rect = shape == 0 && style.is_none();
        let side = r.within(40, if outlined_rect { 4001 } else { 1001 });
        let near = r.within(0, 3) == 0;
        let at = [0; 2].map(|_| match near {
            true => r.pick(&[-1, 1]) * r.within(1700, 2001),
            false => r.within(-1900, 1901),
        });
        let (at, size) = ((at[0], at[1]), aspect(side, n / kinds.len()));
        let seed = r.within(1, 1 << 30).unsigned_abs();
        let top = Top {
            shape,
            style,
            at,
            size,
            seed,
        };
        let (mut seen, board) = (Seen::default(), top.board());
        let scene = Scene::build(&board, &MEASURE);
        sum((0..views).map(|v| {
            let (canvas, scale) = windows().nth(v % 4).unwrap();
            let partly = v % 8 >= 4;
            let (lo, hi) = r.pick(&[(50, 900), (900, 1001), (900, 1001), (1000, 1250)]);
            let bound = if partly { 0.5 } else { 2.0 / 3.0 };
            let zoom = bound * f64::from(r.within(lo, hi)) / 1000.0 * canvas.1 / top.side();
            let zoom = zoom * f64::from(if outlined_rect { r.within(1, 12) } else { 1 });
            let zoom = zoom.clamp(Camera::MIN_ZOOM, Camera::MAX_ZOOM);
            // Where the top's middle goes: so that it lies on the canvas, or across an edge.
            let mut along = |canvas: f64, size: i32| {
                let (half, on) = (canvas / 2.0, f64::from(size) * zoom / 2.0);
                let t = f64::from(r.within(-1000, 1001)) / 1000.0;
                if partly && r.within(0, 3) > 0 {
                    r.pick(&[-1.0, 1.0]) * (half + t * on * 0.95)
                } else {
                    t * (half - on).max(0.0)
                }
            };
            let pan = (along(canvas.0, size.0), along(canvas.1, size.1));
            let middle = (f64::from(at.0), f64::from(at.1));
            let view = panned(centred(canvas, scale, zoom, middle), pan.0, pan.1);
            judge(&mut seen, top, &scene, &board, view)
        }))
    }))
}

#[test]
fn a_box_under_one_centred_shape_keeps_its_hatching() {
    let judged = centred_tops(&[60, 300, 900], 397);
    assert!(judged.promised > 100 && judged.lost > 0, "{judged:?}");
}

#[test]
fn a_box_under_one_shape_anywhere_keeps_its_hatching() {
    let judged = random_tops(48, 8);
    assert!(judged.promised > 100 && judged.lost > 0, "{judged:?}");
    assert!(judged.rim > 0, "{judged:?}");
}

#[test]
#[ignore = "the full sweep of the two samples above; run in release"]
fn a_box_under_any_one_shape_keeps_its_hatching_everywhere() {
    let sides = [
        40, 60, 80, 100, 150, 200, 250, 300, 400, 500, 600, 700, 800, 900, 1000,
    ];
    let (centred, anywhere) = (centred_tops(&sides, 1), random_tops(1920, 50));
    for judged in [centred, anywhere] {
        assert!(judged.promised > judged.views / 3, "{judged:?}");
    }
    assert!(anywhere.rim > 0, "{anywhere:?}");
}

/// The ninth known limit: with its edge on the canvas and past the promised zoom, the box's own
/// outline charges more than the pool, so its fill is never looked at.
#[test]
fn a_box_whose_edge_shows_far_in_keeps_the_outline_it_has_without_a_slot() {
    let top = Top {
        shape: 0,
        style: None,
        at: (1990, 1990),
        size: (8, 8),
        seed: 1,
    };
    let view = centred(CANVAS, 2.0, 8.0, (2000.0, 2000.0));
    let board = top.board();
    let frame = Seen::default().check("rim", &Scene::build(&board, &MEASURE), &board, view);
    let at = frame.at("c").unwrap();
    assert!(!top.promised(view) && !frame.want.pass[at].looked);
    assert!(frame.items[at].rest.1 > SHADE_MAX, "{:?}", frame.items[at]);
    let details = (frame.grants[at].detail, frame.no_slot.steps[at].detail);
    assert_eq!(details, (Detail::Simple, Detail::Simple));
}
