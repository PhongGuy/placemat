//! The entry cap through the public document, and the size estimate's shape.

use placemat_core::board::{Element, Kind, Path, Point};
use placemat_core::edit::{Edit, HISTORY_ENTRIES};

use crate::util::{STUB, arrow, board_of, bound, doc, el, free, id, rect};

#[test]
fn only_the_newest_hundred_entries_undo() {
    let mut d = doc(&board_of(vec![rect("a", "a1", 0, 0)]));
    for _ in 0..HISTORY_ENTRIES + 1 {
        d.apply(
            Edit::Translate {
                ids: vec![id("a")],
                dx: 1,
                dy: 0,
            },
            &STUB,
        )
        .unwrap();
    }
    assert_eq!(d.history_len(), HISTORY_ENTRIES);
    let mut undone = 0;
    while d.undo(&STUB) {
        undone += 1;
    }
    assert_eq!(undone, HISTORY_ENTRIES);
    assert!(
        d.is_dirty(),
        "the loaded state was evicted, so the board stays dirty"
    );
}

#[test]
fn approx_bytes_grows_with_points_and_strings() {
    let small = rect("a", "a1", 0, 0);
    let points: Vec<Point> = (0..1000).map(|i| Point::new(i, i)).collect();
    let long = el(
        "p",
        "a1",
        Kind::Freedraw(Path::new(Point::new(0, 0), points)),
    );
    assert!(long.approx_bytes() >= small.approx_bytes() + 8000);
    let mut labelled = rect("b", "a1", 0, 0);
    if let Kind::Rect(b) = &mut labelled.kind {
        b.label = Some("x".repeat(1000));
    }
    assert!(labelled.approx_bytes() >= small.approx_bytes() + 1000);
}

#[test]
fn approx_bytes_counts_bound_arrow_targets() {
    let (from, to) = ("source_box".repeat(3), "target_box".repeat(3));
    let loose = arrow("x", "a1", free(0, 0), free(9, 9));
    let tied = arrow("x", "a1", bound(&from, 0, 0), bound(&to, 0, 0));
    assert!(tied.approx_bytes() >= loose.approx_bytes() + from.len() + to.len());
}

#[test]
fn history_bytes_counts_what_is_stored() {
    let mut d = doc(&board_of(vec![rect("a", "a1", 0, 0)]));
    assert_eq!(d.history_bytes(), 0);
    d.apply(
        Edit::Translate {
            ids: vec![id("a")],
            dx: 1,
            dy: 0,
        },
        &STUB,
    )
    .unwrap();
    let one = d.history_bytes();
    assert!(one >= 2 * rect("a", "a1", 0, 0).approx_bytes());
    d.undo(&STUB);
    d.apply(
        Edit::Translate {
            ids: vec![id("a")],
            dx: 2,
            dy: 0,
        },
        &STUB,
    )
    .unwrap();
    assert_eq!(d.history_bytes(), one, "a new edit drops the redo entry");
}

#[test]
fn a_delete_pays_for_its_empty_snapshot_slot() {
    let r = rect("a", "a1", 0, 0);
    let mut d = doc(&board_of(vec![r.clone()]));
    d.apply(Edit::Delete { ids: vec![id("a")] }, &STUB).unwrap();
    assert!(d.history_bytes() >= r.approx_bytes() + size_of::<Element>());
}
