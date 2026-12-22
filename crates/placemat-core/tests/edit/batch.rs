//! `Batch` applies edits with no scene and no history, and changes the board as `Document` does.

use placemat_core::board::{Board, Boxed, Kind, Point, Size, load, write};
use placemat_core::edit::{Batch, Edit, EditError, Geometry};

use crate::board_util::fixture;
use crate::util::{STUB, arrow, board_of, bound, changed_lines, el, free, id, rect};

/// A batch over `board` as the loader would hand it over: written, then loaded.
pub fn batch(board: &Board) -> Batch {
    Batch::new(load(write(board).unwrap().as_bytes()).unwrap())
}

pub fn boxed(at: (i32, i32), size: (i32, i32)) -> Boxed {
    Boxed::new(Point::new(at.0, at.1), Size::new(size.0, size.1))
}

fn resize(i: &str, at: (i32, i32), size: (i32, i32)) -> Edit {
    Edit::Resize {
        id: id(i),
        geometry: Geometry::Box {
            at: Point::new(at.0, at.1),
            size: Size::new(size.0, size.1),
        },
    }
}

#[test]
fn normalising_a_negative_box_mirrors_only_the_arrows_bound_to_it() {
    // "n" covers 0..200 by 0..100 stored from its far corner; "m" is an ordinary box.
    let board = board_of(vec![
        el("n", "a1", Kind::Rect(boxed((200, 100), (-200, -100)))),
        rect("m", "a2", 600, 0),
        arrow("x", "a3", bound("n", 2_500, 7_000), free(500, 50)),
        arrow("y", "a4", bound("m", 1_000, 0), bound("n", 0, 10_000)),
        arrow("z", "a5", bound("m", 2_500, 7_000), free(900, 400)),
    ]);
    let mut b = batch(&board);
    let before = write(b.board()).unwrap();
    assert!(b.apply(resize("n", (0, 0), (200, 100)), &STUB).unwrap());
    let after = write(b.board()).unwrap();
    assert_eq!(
        changed_lines(&before, &after),
        [
            ("    at 200 100", "    at 0 0"),
            ("    size -200 -100", "    size 200 100"),
            ("    from \"n\" x=0.25 y=0.7", "    from \"n\" x=0.75 y=0.3"),
            ("    to \"n\" x=0 y=1", "    to \"n\" x=1 y=0"),
        ]
    );
    assert_eq!(write(&b.into_board()).unwrap(), after);
}

#[test]
fn an_edit_that_changes_nothing_reports_false() {
    let mut b = batch(&board_of(vec![rect("a", "a1", 0, 0)]));
    let before = b.board().clone();
    let nothing = Edit::Translate {
        ids: vec![id("missing")],
        dx: 5,
        dy: 5,
    };
    assert!(!b.apply(nothing, &STUB).unwrap());
    assert_eq!(b.board(), &before);
}

#[test]
fn a_refused_edit_leaves_the_board_untouched() {
    let mut b = batch(&board_of(vec![
        rect("a", "a1", 0, 0),
        rect("b", "a2", 400, 0),
    ]));
    let before = b.board().clone();
    // "a" fits after the move and "b" does not, so the whole move is refused.
    let far = Edit::Translate {
        ids: vec![id("a"), id("b")],
        dx: (1 << 24) - 300,
        dy: 0,
    };
    assert!(matches!(
        b.apply(far, &STUB),
        Err(EditError::OutOfRange { .. })
    ));
    let taken = Edit::Insert {
        elements: vec![rect("a", "a3", 0, 0)],
    };
    assert!(matches!(
        b.apply(taken, &STUB),
        Err(EditError::Exists { .. })
    ));
    assert_eq!(b.board(), &before);
}

#[test]
fn a_read_only_board_refuses_every_edit() {
    let loaded = load(fixture("readonly/newer.board").as_bytes()).unwrap();
    let mut b = Batch::new(loaded);
    let before = b.board().clone();
    let ids: Vec<_> = before.elements().map(|e| e.id.clone()).collect();
    assert!(!ids.is_empty());
    assert!(matches!(
        b.apply(Edit::Delete { ids }, &STUB),
        Err(EditError::ReadOnly)
    ));
    assert_eq!(b.board(), &before);
}
