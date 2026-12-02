//! Live follow: drafts of the arrows bound to overridden elements, and what they cost.

use std::time::{Duration, Instant};

use placemat_core::board::{
    Anchor, Arrow, ArrowEnd, Board, Boxed, Element, Kind, LIMITS, Point, Seed, Size,
};
use placemat_core::scene::{FOLLOW_MAX, Scene};

use crate::util::{STUB, arrow, everything, id, rect, z};

fn board_of(elements: Vec<Element>) -> Board {
    let mut b = Board::new();
    for e in elements {
        b.insert(e).unwrap();
    }
    b
}

/// `e` moved by (dx, dy). Arrows stay as they are: their ends here are all bound.
fn moved(e: &Element, dx: i32, dy: i32) -> Element {
    let mut c = e.clone();
    if let Kind::Rect(b) | Kind::Ellipse(b) | Kind::Diamond(b) = &mut c.kind {
        b.at = Point::new(b.at.x + dx, b.at.y + dy);
    } else if !matches!(c.kind, Kind::Arrow(_)) {
        panic!("not a box or arrow: {:?}", c.kind);
    }
    c
}

/// Rects a, b, c in a row; arrow x from a to b, arrow y from b to c.
fn chain() -> Board {
    board_of(vec![
        rect("a", "a1", 0, 0),
        rect("b", "a2", 400, 0),
        rect("c", "a3", 800, 0),
        arrow("x", "a4", "a", "b"),
        arrow("y", "a5", "b", "c"),
    ])
}

/// `board` with each of `overrides` written over its namesake.
fn committed(board: &Board, overrides: &[Element]) -> Board {
    let mut b = board.clone();
    for e in overrides {
        b.insert(e.clone()).unwrap();
    }
    b
}

#[test]
fn a_dependent_matches_the_scene_built_from_the_committed_board() {
    let board = chain();
    let scene = Scene::build(&board, &STUB);
    let a = moved(board.get(&id("a")).unwrap(), 30, 40);
    let got = scene.dependents(&board, std::slice::from_ref(&a), &STUB);
    let after = committed(&board, &[a]);
    let want = Scene::draft(after.get(&id("x")).unwrap(), &after, &STUB);
    assert_eq!(got, vec![(id("x"), want.clone())]);
    let built = Scene::build(&after, &STUB);
    let v = built
        .visible(everything())
        .find(|v| *v.id == id("x"))
        .unwrap();
    assert_eq!(
        (v.bounds, v.origin, v.geometry),
        (want.bounds, want.origin, &want.geometry)
    );
}

#[test]
fn an_arrow_bound_to_two_overrides_is_drafted_once_in_paint_order() {
    let board = chain();
    let scene = Scene::build(&board, &STUB);
    let b = moved(board.get(&id("b")).unwrap(), 0, 60);
    let a = moved(board.get(&id("a")).unwrap(), 0, -60);
    let overrides = [b, a];
    let got = scene.dependents(&board, &overrides, &STUB);
    let after = committed(&board, &overrides);
    let want: Vec<_> = ["x", "y"]
        .iter()
        .map(|i| {
            (
                id(i),
                Scene::draft(after.get(&id(i)).unwrap(), &after, &STUB),
            )
        })
        .collect();
    assert_eq!(got, want);
}

#[test]
fn an_overridden_arrow_is_not_a_dependent_and_no_overrides_draft_nothing() {
    let board = chain();
    let scene = Scene::build(&board, &STUB);
    let a = moved(board.get(&id("a")).unwrap(), 5, 5);
    let x = board.get(&id("x")).unwrap().clone();
    assert!(scene.dependents(&board, &[a, x], &STUB).is_empty());
    assert!(scene.dependents(&board, &[], &STUB).is_empty());
}

/// Rects a and b with `n` arrows from a to b.
fn fan(n: usize) -> Board {
    let mut all = vec![rect("a", "a1", 0, 0), rect("b", "a2", 400, 0)];
    all.extend((0..n).map(|i| arrow(&format!("n{i:05}"), "a3", "a", "b")));
    board_of(all)
}

#[test]
fn past_follow_max_nothing_follows_and_at_it_every_arrow_does() {
    let board = fan(FOLLOW_MAX + 1);
    let scene = Scene::build(&board, &STUB);
    let a = moved(board.get(&id("a")).unwrap(), 1, 1);
    assert!(
        scene
            .dependents(&board, std::slice::from_ref(&a), &STUB)
            .is_empty()
    );
    let one = board.get(&id("n00000")).unwrap().clone();
    assert_eq!(scene.dependents(&board, &[a, one], &STUB).len(), FOLLOW_MAX);
}

/// `n` elements (a multiple of five) in rows of a hundred, each run of five a rect, an
/// ellipse, a diamond, an arrow from the diamond's right side to the next rect's left side,
/// and a labelled rect.
pub fn bound_grid(n: usize) -> Board {
    let name = |i: usize| format!("g{i:05}");
    let mut b = Board::new();
    for i in 0..n {
        let x = i32::try_from(i % 100).unwrap() * 120;
        let y = i32::try_from(i / 100).unwrap() * 120;
        let mut body = Boxed::new(Point::new(x + 10, y + 20), Size::new(100, 80));
        let end = |t: usize, ax: u16| ArrowEnd::Bound {
            target: id(&name(t)),
            anchor: Anchor::new(ax, 5_000),
        };
        let kind = match i % 5 {
            0 => Kind::Rect(body),
            1 => Kind::Ellipse(body),
            2 => Kind::Diamond(body),
            3 => Kind::Arrow(Arrow::new(end(i - 1, 10_000), end(i + 1, 0))),
            _ => {
                body.label = Some(format!("Label {i}"));
                Kind::Rect(body)
            }
        };
        let seed = Seed::new(u32::try_from(i).unwrap()).unwrap();
        b.insert(Element::new(id(&name(i)), seed, z("a1"), kind))
            .unwrap();
    }
    b
}

/// A board within the element limit holding `arrows` bound arrows: a [`bound_grid`] whose
/// runs each also carry extra arrows from the diamond's bottom to the labelled rect's bottom.
fn crowded_grid(arrows: usize) -> Board {
    // Each run of five holds one arrow, so the runs that fit beside the extra arrows decide both.
    let runs = (LIMITS.elements - arrows) / 4;
    let mut b = bound_grid(5 * runs);
    for k in 0..arrows - runs {
        let run = 5 * (k % runs);
        let end = |t: usize| ArrowEnd::Bound {
            target: id(&format!("g{t:05}")),
            anchor: Anchor::new(5_000, 10_000),
        };
        let kind = Kind::Arrow(Arrow::new(end(run + 2), end(run + 4)));
        let seed = Seed::new(u32::try_from(LIMITS.elements + k).unwrap()).unwrap();
        b.insert(Element::new(id(&format!("h{k:05}")), seed, z("a1"), kind))
            .unwrap();
    }
    b
}

#[test]
#[ignore = "release timing: see the dependents task's Verify line"]
fn dependents_benchmark() {
    let board = bound_grid(10_000);
    let scene = Scene::build(&board, &STUB);
    let all: Vec<Element> = board.elements().map(|e| moved(e, 7, 3)).collect();
    let (follow, capped) = follow_only(&board, FOLLOW_MAX);
    let base = median(&scene, &board, &all, 0);
    let at_follow = median(&scene, &board, &capped, follow);
    let each = at_follow.saturating_sub(base) / u32::try_from(follow.max(1)).unwrap();
    println!(
        "dependents, 10,000 elements: select-all {base:?}; \
         {follow} following {at_follow:?}, {each:?} each"
    );
    let big = crowded_grid(FOLLOW_MAX + 1);
    let n = big.elements().count();
    let big_scene = Scene::build(&big, &STUB);
    let (follow, capped) = follow_only(&big, FOLLOW_MAX);
    assert_eq!(follow, FOLLOW_MAX);
    let at_cap = median(&big_scene, &big, &capped, follow);
    println!("dependents, {n} elements: {follow} following (FOLLOW_MAX) {at_cap:?}");
}

/// Every shape of `board` moved, plus its arrows past the first `limit` unchanged, so exactly
/// the returned count of arrows follow.
fn follow_only(board: &Board, limit: usize) -> (usize, Vec<Element>) {
    let is_arrow = |e: &&Element| matches!(e.kind, Kind::Arrow(_));
    let mut overrides: Vec<Element> = board
        .elements()
        .filter(|e| !is_arrow(e))
        .map(|e| moved(e, 7, 3))
        .collect();
    let follow = limit.min(board.elements().filter(is_arrow).count());
    overrides.extend(board.elements().filter(is_arrow).skip(follow).cloned());
    (follow, overrides)
}

/// The median of 21 timed `dependents` calls, each checked to draft `want` arrows.
fn median(scene: &Scene, board: &Board, overrides: &[Element], want: usize) -> Duration {
    let mut times: Vec<_> = (0..21)
        .map(|_| {
            let start = Instant::now();
            let n = scene.dependents(board, overrides, &STUB).len();
            let t = start.elapsed();
            assert_eq!(n, want, "drafted arrows");
            t
        })
        .collect();
    times.sort();
    times[10]
}
