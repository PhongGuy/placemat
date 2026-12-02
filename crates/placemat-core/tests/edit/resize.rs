//! Edit::Resize applied by the document: only the geometry lines change, undo restores them.

use placemat_core::board::{Limit, Point, Size};
use placemat_core::edit::{Edit, EditError, Geometry, LineEnd};

use crate::board_util::ALL_KINDS;
use crate::util::{STUB, doc_from_text, id, text};

/// The second rect of `ALL_KINDS`: at 480 120, size 200 100; arrow `9rLm2xQe` ends on its left side.
const RECT: &str = "7hWc4nRd";
const RECT_LINES: &str = "at 480 120\n    seed 288140027\n    size 200 100";
/// At 580 220 with points 0 0, 0 100, -0.5 1.5.
const LINE: &str = "e5Gp0vXa";
const LINE_POINTS: &str = "points 0 0 0 100 -0.5 1.5";
/// Free from 120 340 to -40 -7.
const ARROW: &str = "aFree001";
const BOUND: &str = "9rLm2xQe";

fn boxed(at: (i32, i32), size: (i32, i32)) -> Geometry {
    Geometry::Box {
        at: Point::new(at.0, at.1),
        size: Size::new(size.0, size.1),
    }
}

fn tip(end: LineEnd, x: i32, y: i32) -> Geometry {
    Geometry::End {
        end,
        to: Point::new(x, y),
    }
}

fn resize(i: &str, geometry: Geometry) -> Edit {
    Edit::Resize {
        id: id(i),
        geometry,
    }
}

/// `ALL_KINDS` after one resize that must land as one undo step.
fn resized(i: &str, geometry: Geometry) -> String {
    let mut d = doc_from_text(ALL_KINDS);
    let changed = d.apply(resize(i, geometry), &STUB).unwrap();
    assert!(changed, "the resize changed nothing");
    assert_eq!(d.history_len(), 1, "one resize is one undo step");
    text(&d)
}

#[test]
fn a_box_resize_changes_only_the_size_line() {
    let want = ALL_KINDS.replacen(
        RECT_LINES,
        "at 480 120\n    seed 288140027\n    size 260 140",
        1,
    );
    assert_eq!(resized(RECT, boxed((480, 120), (260, 140))), want);
}

#[test]
fn a_box_resize_from_the_top_left_changes_at_and_size() {
    let want = ALL_KINDS.replacen(
        RECT_LINES,
        "at 440 100\n    seed 288140027\n    size 240 120",
        1,
    );
    assert_eq!(resized(RECT, boxed((440, 100), (240, 120))), want);
}

#[test]
fn a_line_end_changes_only_the_points_line() {
    // `to` is in world tenths; the origin stays at 580 220, so only `points` changes.
    let last = ALL_KINDS.replacen(LINE_POINTS, "points 0 0 0 100 2.5 6", 1);
    assert_eq!(resized(LINE, tip(LineEnd::End, 5825, 2260)), last);
    let first = ALL_KINDS.replacen(LINE_POINTS, "points -1 -1 0 100 -0.5 1.5", 1);
    assert_eq!(resized(LINE, tip(LineEnd::Start, 5790, 2190)), first);
}

#[test]
fn an_arrow_free_end_changes_only_its_own_line() {
    let to = ALL_KINDS.replacen("to -40 -7", "to 10 3", 1);
    assert_eq!(resized(ARROW, tip(LineEnd::End, 100, 30)), to);
    let from = ALL_KINDS.replacen("from 120 340", "from 120 341", 1);
    assert_eq!(resized(ARROW, tip(LineEnd::Start, 1200, 3410)), from);
}

#[test]
fn undo_restores_the_original_bytes_and_redo_the_resize() {
    let mut d = doc_from_text(ALL_KINDS);
    d.apply(resize(RECT, boxed((440, 100), (240, 120))), &STUB)
        .unwrap();
    let after = text(&d);
    assert!(d.undo(&STUB));
    assert_eq!(text(&d), ALL_KINDS);
    assert!(!d.is_dirty());
    assert!(d.redo(&STUB));
    assert_eq!(text(&d), after);
}

#[test]
fn a_resize_equal_to_the_element_records_nothing() {
    let mut d = doc_from_text(ALL_KINDS);
    for (i, g) in [
        (RECT, boxed((480, 120), (200, 100))),
        (LINE, tip(LineEnd::End, 5795, 2215)),
        (ARROW, tip(LineEnd::End, -400, -70)),
    ] {
        assert!(!d.apply(resize(i, g), &STUB).unwrap(), "{i}");
    }
    assert_eq!(d.history_len(), 0);
    assert!(!d.is_dirty());
    assert_eq!(text(&d), ALL_KINDS);
}

#[test]
fn a_resize_that_does_not_fit_the_element_records_nothing() {
    let mut d = doc_from_text(ALL_KINDS);
    for (i, g) in [
        (LINE, boxed((0, 0), (10, 10))),
        (RECT, tip(LineEnd::End, 0, 0)),
        (BOUND, tip(LineEnd::Start, 0, 0)),
        ("q1Nf3jTb", boxed((0, 0), (10, 10))),
        ("f7Hj2kLm", tip(LineEnd::End, 0, 0)),
        ("zz404zzz", boxed((0, 0), (10, 10))),
    ] {
        assert!(!d.apply(resize(i, g), &STUB).unwrap(), "{i}");
    }
    assert_eq!(d.history_len(), 0);
    assert_eq!(text(&d), ALL_KINDS);
}

#[test]
fn a_resize_past_the_coordinate_range_is_refused() {
    const COORD_MAX: i32 = 1 << 24;
    let mut d = doc_from_text(ALL_KINDS);
    for (i, g) in [
        (RECT, boxed((480, 120), (COORD_MAX + 1, 100))),
        (RECT, boxed((COORD_MAX + 1, 120), (200, 100))),
        // A line point lies at most 10 * COORD_MAX tenths from the origin at 580 220.
        (LINE, tip(LineEnd::End, 5800 + 10 * COORD_MAX + 1, 2200)),
        (ARROW, tip(LineEnd::End, 10 * (COORD_MAX + 1), 0)),
    ] {
        match d.apply(resize(i, g), &STUB) {
            Err(EditError::Limit(r)) => assert_eq!(r.limit, Limit::Range, "{i}"),
            other => panic!("{i}: expected a range refusal, got {other:?}"),
        }
    }
    assert_eq!(d.history_len(), 0);
    assert_eq!(text(&d), ALL_KINDS);
}

#[test]
fn a_read_only_board_refuses_a_resize() {
    let mut d = doc_from_text(&ALL_KINDS.replacen("version=0", "version=1", 1));
    assert!(matches!(
        d.apply(resize(RECT, boxed((0, 0), (10, 10))), &STUB),
        Err(EditError::ReadOnly)
    ));
    assert_eq!(d.history_len(), 0);
}

#[test]
fn a_bound_arrow_follows_its_resized_target_and_back_on_undo() {
    let mut d = doc_from_text(ALL_KINDS);
    let before = d.scene().bounds_of(&id(BOUND)).unwrap();
    // The arrow ends on the rect's left side, which moves right by 120.
    d.apply(resize(RECT, boxed((600, 120), (80, 100))), &STUB)
        .unwrap();
    assert_ne!(d.scene().bounds_of(&id(BOUND)).unwrap(), before);
    assert!(d.undo(&STUB));
    assert_eq!(d.scene().bounds_of(&id(BOUND)).unwrap(), before);
}
