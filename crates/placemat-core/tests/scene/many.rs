//! invalidate_many against a fresh build, including moved, re-ordered, removed and freed elements.

use std::collections::BTreeSet;

use placemat_core::board::{Anchor, Arrow, ArrowEnd, Board, Element, Kind, Point, Seed};
use placemat_core::scene::Scene;

use crate::util::{STUB, arrow, everything, id, rect, rows, z};

fn ids(list: &[&str]) -> BTreeSet<placemat_core::board::ElementId> {
    list.iter().map(|s| id(s)).collect()
}

#[test]
fn many_changes_match_a_fresh_build() {
    let mut board = Board::new();
    board.insert(rect("a", "a1", 0, 0)).unwrap();
    board.insert(rect("b", "a2", 400, 0)).unwrap();
    board.insert(rect("c", "a3", 800, 0)).unwrap();
    board.insert(arrow("x", "a4", "a", "b")).unwrap();
    board.insert(arrow("y", "a5", "b", "c")).unwrap();
    let mut scene = Scene::build(&board, &STUB);
    let y_before = scene.bounds_of(&id("y")).unwrap();

    board.insert(rect("a", "a1", 0, 300)).unwrap();
    board.insert(rect("c", "a05", 900, 0)).unwrap(); // moved and sent to the bottom
    board.remove(&id("b"));
    let freed = Arrow::new(
        ArrowEnd::Bound {
            target: id("a"),
            anchor: Anchor::new(10_000, 5_000),
        },
        ArrowEnd::Free(Point::new(400, 50)),
    );
    board
        .insert(Element::new(
            id("x"),
            Seed::new(2).unwrap(),
            z("a4"),
            Kind::Arrow(freed),
        ))
        .unwrap();
    scene.invalidate_many(&board, &STUB, &ids(&["a", "b", "c", "x"]));

    let fresh = Scene::build(&board, &STUB);
    assert_eq!(rows(&scene, everything()), rows(&fresh, everything()));
    // y was not in the set but follows c, so it was regenerated.
    assert_ne!(scene.bounds_of(&id("y")).unwrap(), y_before);

    // The arrow links must survive the batch: single moves of each endpoint redraw x and y.
    board.insert(rect("a", "a1", 50, 600)).unwrap();
    scene.invalidate(&board, &STUB, &id("a"));
    board.insert(rect("c", "a05", 1200, 200)).unwrap();
    scene.invalidate(&board, &STUB, &id("c"));
    assert_eq!(
        rows(&scene, everything()),
        rows(&Scene::build(&board, &STUB), everything())
    );
}

#[test]
fn moving_a_thousand_elements_matches_a_fresh_build() {
    let mut board = Board::new();
    for i in 0..1000 {
        board
            .insert(rect(&format!("r{i}"), "a1", i * 10, 0))
            .unwrap();
    }
    for i in 0..100 {
        let (from, to) = (format!("r{i}"), format!("r{}", i + 500));
        board
            .insert(arrow(&format!("w{i}"), "a2", &from, &to))
            .unwrap();
    }
    let mut scene = Scene::build(&board, &STUB);
    let mut moved = BTreeSet::new();
    for i in 0..1000 {
        board
            .insert(rect(&format!("r{i}"), "a1", i * 10 + 7, 3))
            .unwrap();
        moved.insert(id(&format!("r{i}")));
    }
    scene.invalidate_many(&board, &STUB, &moved);
    assert_eq!(
        rows(&scene, everything()),
        rows(&Scene::build(&board, &STUB), everything())
    );
}

#[test]
fn an_empty_set_changes_nothing() {
    let mut board = Board::new();
    board.insert(rect("a", "a1", 0, 0)).unwrap();
    let mut scene = Scene::build(&board, &STUB);
    let before = rows(&scene, everything());
    scene.invalidate_many(&board, &STUB, &BTreeSet::new());
    assert_eq!(rows(&scene, everything()), before);
}
