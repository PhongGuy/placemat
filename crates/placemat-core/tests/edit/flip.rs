//! Normalising a stored negative box mirrors the anchors bound to it, in the edit and the preview.

use placemat_core::board::{Board, Boxed, Kind, Point, Size, load, write};
use placemat_core::edit::{Document, Edit, Geometry};
use placemat_core::scene::Scene;

use crate::util::{STUB, arrow, board_of, bound, changed_lines, doc, el, free, id, text};

/// Rect n over 0..200 by 0..100 stored with size (w, h), and arrow x bound to it at (0.25, 0.7).
fn mirrored(w: i32, h: i32) -> Board {
    let at = Point::new(if w < 0 { 200 } else { 0 }, if h < 0 { 100 } else { 0 });
    board_of(vec![
        el("n", "a1", Kind::Rect(Boxed::new(at, Size::new(w, h)))),
        arrow("x", "a2", bound("n", 2_500, 7_000), free(500, 50)),
    ])
}

fn resize_n(at: (i32, i32), size: (i32, i32)) -> Edit {
    Edit::Resize {
        id: id("n"),
        geometry: Geometry::Box {
            at: Point::new(at.0, at.1),
            size: Size::new(size.0, size.1),
        },
    }
}

#[test]
fn normalising_both_axes_mirrors_both_fractions_in_one_step() {
    let mut d = doc(&mirrored(-200, -100));
    let before = text(&d);
    assert!(d.apply(resize_n((0, 0), (200, 100)), &STUB).unwrap());
    let after = text(&d);
    assert_eq!(
        changed_lines(&before, &after),
        [
            ("    at 200 100", "    at 0 0"),
            ("    size -200 -100", "    size 200 100"),
            ("    from \"n\" x=0.25 y=0.7", "    from \"n\" x=0.75 y=0.3"),
        ]
    );
    assert_eq!(d.history_len(), 1);
    assert!(d.undo(&STUB));
    assert_eq!(text(&d), before);
}

#[test]
fn normalising_one_axis_mirrors_only_that_fraction() {
    let mut d = doc(&mirrored(200, -100));
    let before = text(&d);
    d.apply(resize_n((0, 0), (200, 100)), &STUB).unwrap();
    let after = text(&d);
    assert_eq!(
        changed_lines(&before, &after),
        [
            ("    at 0 100", "    at 0 0"),
            ("    size 200 -100", "    size 200 100"),
            ("    from \"n\" x=0.25 y=0.7", "    from \"n\" x=0.25 y=0.3"),
        ]
    );
}

#[test]
fn a_positive_box_keeps_its_fractions() {
    let mut d = doc(&mirrored(200, 100));
    let before = text(&d);
    d.apply(resize_n((0, 0), (400, 50)), &STUB).unwrap();
    let after = text(&d);
    assert_eq!(
        changed_lines(&before, &after),
        [("    size 200 100", "    size 400 50")]
    );
}

#[test]
fn both_ends_on_one_box_mirror_together() {
    let board = board_of(vec![
        el(
            "n",
            "a1",
            Kind::Rect(Boxed::new(Point::new(200, 100), Size::new(-200, -100))),
        ),
        arrow("y", "a2", bound("n", 1_000, 0), bound("n", 0, 10_000)),
    ]);
    let mut d = doc(&board);
    let before = text(&d);
    d.apply(resize_n((0, 0), (200, 100)), &STUB).unwrap();
    let after = text(&d);
    let lines = changed_lines(&before, &after);
    assert_eq!(
        lines[2..],
        [
            ("    from \"n\" x=0.1 y=0", "    from \"n\" x=0.9 y=1"),
            ("    to \"n\" x=0 y=1", "    to \"n\" x=1 y=0"),
        ]
    );
}

#[test]
fn the_preview_mirrors_as_the_edit_does() {
    let board = mirrored(-200, -100);
    let d = doc(&board);
    let mut n = board.get(&id("n")).unwrap().clone();
    if let Kind::Rect(b) = &mut n.kind {
        (b.at, b.size) = (Point::new(0, 0), Size::new(200, 100));
    }
    let got = d.scene().dependents(d.board(), &[n], &STUB);
    let mut after = doc(&board);
    after.apply(resize_n((0, 0), (200, 100)), &STUB).unwrap();
    let want = Scene::draft(after.board().get(&id("x")).unwrap(), after.board(), &STUB);
    assert_eq!(got, vec![(id("x"), want)]);
}

#[test]
fn the_edit_finds_the_bound_arrows_on_the_board_not_in_the_scene() {
    // An empty scene knows no arrows, so the mirrored anchor can only come from the board.
    let loaded = load(write(&mirrored(-200, -100)).unwrap().as_bytes()).unwrap();
    let mut d = Document::new(loaded, Scene::default());
    let before = text(&d);
    assert!(d.apply(resize_n((0, 0), (200, 100)), &STUB).unwrap());
    let after = text(&d);
    assert_eq!(
        changed_lines(&before, &after),
        [
            ("    at 200 100", "    at 0 0"),
            ("    size -200 -100", "    size 200 100"),
            ("    from \"n\" x=0.25 y=0.7", "    from \"n\" x=0.75 y=0.3"),
        ]
    );
    assert!(d.undo(&STUB));
    assert_eq!(text(&d), before);
}
