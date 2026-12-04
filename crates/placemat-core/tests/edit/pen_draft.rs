//! The pen's live draft: built at the press, rebuilt only when a point is taken, the scene's own
//! geometry, unsimplified, and never further than the tolerance from what commits.

use std::sync::Arc;

use placemat_core::board::{Point, write};
use placemat_core::scene::Scene;

use crate::create::{empty, feed, left, mv, tools, up};
use crate::pen::{drag, inserted, path, pen, stroke};
use crate::style::canonical;
use crate::util::STUB;

fn draft_len(t: &placemat_core::edit::Tools) -> usize {
    path(t.ink().expect("a draft").0).points.len()
}

/// Distance from `p` to the polyline through `line`.
fn to_polyline(p: (f64, f64), line: &[(f64, f64)]) -> f64 {
    let seg = |a: (f64, f64), b: (f64, f64)| {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len2 = dx * dx + dy * dy;
        let t = if len2 == 0.0 {
            0.0
        } else {
            (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0)
        };
        (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
    };
    if line.len() == 1 {
        return seg(line[0], line[0]);
    }
    line.windows(2)
        .map(|w| seg(w[0], w[1]))
        .fold(f64::INFINITY, f64::min)
}

fn world(p: &placemat_core::board::Path) -> Vec<(f64, f64)> {
    p.points
        .iter()
        .map(|q| {
            (
                f64::from(p.at.x) + f64::from(q.x) / 10.0,
                f64::from(p.at.y) + f64::from(q.y) / 10.0,
            )
        })
        .collect()
}

#[test]
fn no_draft_while_idle_and_a_dot_at_the_press() {
    let (mut t, mut d) = (tools(), empty());
    pen(&mut t, &mut d);
    assert!(t.ink().is_none());
    feed(&mut t, &mut d, left(40.0, 40.0), 1.0);
    let (e, built) = t.ink().expect("the press shows a dot");
    assert_eq!(path(e).points, [Point::new(0, 0)]);
    assert_eq!(
        **built,
        Scene::draft(e, d.board(), &STUB),
        "the scene's own geometry"
    );
}

#[test]
fn the_draft_is_rebuilt_only_when_a_point_is_taken() {
    let (mut t, mut d) = (tools(), empty());
    pen(&mut t, &mut d);
    feed(&mut t, &mut d, left(0.0, 0.0), 1.0);
    assert_eq!(
        feed(&mut t, &mut d, mv(3.0, 0.0, false), 1.0),
        placemat_core::edit::Effect::Redraw
    );
    let before = Arc::clone(t.ink().unwrap().1);
    assert_eq!(
        feed(&mut t, &mut d, mv(3.2, 0.0, false), 1.0),
        placemat_core::edit::Effect::None,
        "under a pixel"
    );
    assert!(
        Arc::ptr_eq(&before, t.ink().unwrap().1),
        "a skipped move keeps the outline"
    );
    feed(&mut t, &mut d, mv(6.0, 0.0, false), 1.0);
    assert!(
        !Arc::ptr_eq(&before, t.ink().unwrap().1),
        "a taken point rebuilds it"
    );
    assert_eq!(draft_len(&t), 3);
    let (e, built) = t.ink().unwrap();
    assert_eq!(**built, Scene::draft(e, d.board(), &STUB));
}

#[test]
fn the_draft_is_unsimplified_and_the_commit_is_not() {
    let (mut t, mut d) = (tools(), empty());
    pen(&mut t, &mut d);
    let run: Vec<(f64, f64)> = (0..=20).map(|k| (f64::from(k) * 5.0, 0.0)).collect();
    drag(&mut t, &mut d, &run, 1.0);
    assert_eq!(draft_len(&t), 21);
    let done = feed(&mut t, &mut d, up(100.0, 0.0), 1.0);
    assert_eq!(path(inserted(&done)).points.len(), 2);
    assert!(t.ink().is_none(), "no draft once committed");
}

#[test]
fn the_commit_stays_within_tolerance_of_the_draft() {
    // Width 2 at zoom 1: tolerance 0.375, plus up to half a tenth per axis of rounding on
    // the draft and on the commit (0.0707 each).
    let (mut t, mut d) = (tools(), empty());
    pen(&mut t, &mut d);
    let wave: Vec<(f64, f64)> = (0..200)
        .map(|k| (f64::from(k) * 3.0, 40.0 * (f64::from(k) * 0.08).sin()))
        .collect();
    drag(&mut t, &mut d, &wave, 1.0);
    let drawn = world(path(t.ink().unwrap().0));
    let last = wave[wave.len() - 1];
    let done = feed(&mut t, &mut d, up(last.0, last.1), 1.0);
    let kept = world(path(inserted(&done)));
    assert!(kept.len() < drawn.len(), "something was simplified away");
    for p in &drawn {
        let off = to_polyline(*p, &kept);
        assert!(
            off <= 0.375 + 0.15,
            "{p:?} is {off} from the committed line"
        );
    }
}

#[test]
fn a_pen_stroke_writes_the_canonical_pen_fixture() {
    // Integer inputs and no trig, so every platform rounds the same tenths.
    let (mut t, mut d) = (tools(), empty());
    pen(&mut t, &mut d);
    let curve: Vec<(f64, f64)> = (0..=40)
        .map(|k| (f64::from(k) * 3.0, f64::from(k * k) / 8.0))
        .collect();
    stroke(&mut t, &mut d, &curve, 1.0);
    let written = write(d.board()).unwrap();
    assert_eq!(
        written,
        canonical("pen"),
        "regenerate pen.board only after reading the diff"
    );
}
