//! Applying, undoing and redoing edits, selection around them, and the saved-state marker.

use placemat_core::board::{Kind, Path, Point, Text, write};
use placemat_core::edit::{Edit, EditError, StateId};

use crate::util::{STUB, arrow, board_of, bound, doc, el, free, id, rect, text};

pub fn translate(list: &[&str], dx: i32, dy: i32) -> Edit {
    Edit::Translate {
        ids: list.iter().map(|s| id(s)).collect(),
        dx,
        dy,
    }
}

pub fn delete(list: &[&str]) -> Edit {
    Edit::Delete {
        ids: list.iter().map(|s| id(s)).collect(),
    }
}

fn path(x: i32, y: i32) -> Kind {
    Kind::Line(Path::new(
        Point::new(x, y),
        vec![Point::new(0, 0), Point::new(100, 0)],
    ))
}

fn words(x: i32, y: i32) -> Kind {
    Kind::Text(Text::new(Point::new(x, y), "hi".into()))
}

#[test]
fn translate_moves_every_kind_and_one_undo_takes_it_back() {
    let before = board_of(vec![
        rect("a", "a1", 0, 0),
        el("l", "a2", path(10, 10)),
        el("t", "a3", words(20, 20)),
        arrow("f", "a4", free(0, 0), free(100, 0)),
        arrow("g", "a5", bound("a", 10_000, 5_000), free(300, 0)),
    ]);
    let after = board_of(vec![
        rect("a", "a1", 5, -3),
        el("l", "a2", path(15, 7)),
        el("t", "a3", words(25, 17)),
        arrow("f", "a4", free(5, -3), free(105, -3)),
        arrow("g", "a5", bound("a", 10_000, 5_000), free(305, -3)),
    ]);
    let mut d = doc(&before);
    assert!(
        d.apply(translate(&["a", "l", "t", "f", "g"], 5, -3), &STUB)
            .unwrap()
    );
    assert_eq!(text(&d), write(&after).unwrap());
    assert!(d.undo(&STUB));
    assert_eq!(text(&d), write(&before).unwrap());
    assert!(!d.undo(&STUB));
    assert!(d.redo(&STUB));
    assert_eq!(text(&d), write(&after).unwrap());
    assert!(!d.redo(&STUB));
}

#[test]
fn no_op_edits_record_nothing() {
    let mut d = doc(&board_of(vec![
        rect("a", "a1", 0, 0),
        rect("b", "a2", 400, 0),
        arrow("x", "a3", bound("a", 0, 0), bound("b", 0, 0)),
    ]));
    assert!(!d.apply(translate(&["a"], 0, 0), &STUB).unwrap());
    assert!(!d.apply(translate(&["x"], 10, 10), &STUB).unwrap());
    assert!(!d.apply(translate(&["missing"], 10, 10), &STUB).unwrap());
    assert!(!d.apply(delete(&[]), &STUB).unwrap());
    assert_eq!(d.state(), StateId::LOADED);
    assert!(!d.undo(&STUB));
}

#[test]
fn out_of_range_refuses_the_whole_edit() {
    let before = board_of(vec![rect("a", "a1", 0, 0), rect("b", "a2", 16_777_200, 0)]);
    let mut d = doc(&before);
    let r = d.apply(translate(&["a", "b"], 100, 0), &STUB);
    assert!(
        matches!(r, Err(EditError::OutOfRange { ref id }) if id.as_str() == "b"),
        "{r:?}"
    );
    assert_eq!(text(&d), write(&before).unwrap());
    assert_eq!(d.state(), StateId::LOADED);
    let r = d.apply(translate(&["a"], i32::MAX, i32::MIN), &STUB);
    assert!(
        matches!(r, Err(EditError::OutOfRange { ref id }) if id.as_str() == "a"),
        "{r:?}"
    );
    assert_eq!(text(&d), write(&before).unwrap());
}

#[test]
fn state_ids_never_repeat_and_dirty_follows_the_saved_state() {
    let mut d = doc(&board_of(vec![rect("a", "a1", 0, 0)]));
    assert_eq!(d.state(), StateId::LOADED);
    assert!(!d.is_dirty());
    d.apply(translate(&["a"], 1, 0), &STUB).unwrap();
    let s1 = d.state();
    assert_ne!(s1, StateId::LOADED);
    assert!(d.is_dirty());
    d.undo(&STUB);
    assert_eq!(d.state(), StateId::LOADED);
    assert!(!d.is_dirty());
    d.apply(translate(&["a"], 2, 0), &STUB).unwrap();
    let s2 = d.state();
    assert_ne!(s2, s1);
    assert_ne!(s2, StateId::LOADED);
    d.mark_saved();
    assert!(!d.is_dirty());
    d.undo(&STUB);
    assert!(d.is_dirty());
    d.redo(&STUB);
    assert!(!d.is_dirty());
}

#[test]
fn moving_one_shape_changes_exactly_its_at_line() {
    let before = board_of(vec![
        rect("a", "a1", 0, 0),
        rect("b", "a2", 400, 0),
        arrow("x", "a3", bound("a", 10_000, 5_000), bound("b", 0, 5_000)),
    ]);
    let mut d = doc(&before);
    d.apply(translate(&["a"], 15, -3), &STUB).unwrap();
    let (old, new) = (write(&before).unwrap(), text(&d));
    let changed: Vec<(&str, &str)> = old
        .lines()
        .zip(new.lines())
        .filter(|(o, n)| o != n)
        .collect();
    assert_eq!(old.lines().count(), new.lines().count());
    assert_eq!(changed, [("    at 0 0", "    at 15 -3")]);
}

#[test]
fn a_diverged_document_stays_dirty_through_undo_until_saved() {
    let mut d = doc(&board_of(vec![rect("a", "a1", 0, 0)]));
    assert!(!d.is_dirty());
    d.mark_diverged();
    assert!(d.is_dirty());
    d.apply(delete(&["a"]), &STUB).unwrap();
    assert!(
        d.is_dirty(),
        "an edit after a divergence must not land on the diverged id"
    );
    d.undo(&STUB);
    assert!(
        d.is_dirty(),
        "undo back to the loaded state must not read clean"
    );
    d.mark_saved();
    assert!(!d.is_dirty());
}
