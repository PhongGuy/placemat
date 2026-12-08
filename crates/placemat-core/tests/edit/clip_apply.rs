//! A parsed paste or a duplicate applied to a document: one undo step, selection on the new
//! shapes, offsets, bounds, and refusals.

use placemat_core::board::{Board, Rng, VERSION, WriteError, write};
use placemat_core::edit::clip::{PasteError, copy, duplicate, parse};
use placemat_core::edit::{Edit, EditError, Selection};
use placemat_core::scene::Scene;

use crate::clip_bind::bound_to_unknown;
use crate::clip_copy::linked;
use crate::clip_paste::elements;
use crate::util::{STUB, arrow, board_of, bound, doc, doc_from_text, rect, sel, text};

#[test]
fn bounds_are_the_scene_bounds_of_the_shapes() {
    let src = board_of(vec![rect("a", "a1", 0, 0), rect("c", "a2", 0, 400)]);
    let clip = parse(
        &write(&src).unwrap(),
        &Board::new(),
        &mut Rng::seeded(5),
        &STUB,
    )
    .unwrap();
    assert_eq!(
        clip.bounds(&STUB),
        Scene::build(&src, &STUB).bounds().unwrap()
    );
}

#[test]
fn bounds_include_kept_and_freed_arrow_ends() {
    let src = linked_pair();
    let kept = parse(
        &write(&src).unwrap(),
        &Board::new(),
        &mut Rng::seeded(5),
        &STUB,
    )
    .unwrap();
    assert_eq!(
        kept.bounds(&STUB),
        Scene::build(&src, &STUB).bounds().unwrap()
    );

    // The freed end sits at the origin, so the bounds must reach it rather than the lost node.
    let freed = parse(
        &bound_to_unknown(),
        &Board::new(),
        &mut Rng::seeded(5),
        &STUB,
    )
    .unwrap();
    let want = freed.bounds(&STUB);
    let mut d = doc(&Board::new());
    assert!(d.apply(freed.into_insert(0, 0).unwrap(), &STUB).unwrap());
    assert_eq!(want, d.scene().bounds().unwrap());
}

/// Two rects and an arrow bound from one to the other.
fn linked_pair() -> Board {
    board_of(vec![
        rect("a", "a1", 0, 0),
        rect("b", "a2", 400, 0),
        arrow("x", "a3", bound("a", 10_000, 5_000), bound("b", 0, 5_000)),
    ])
}

#[test]
fn a_paste_is_one_undo_step_and_selects_exactly_the_pasted_shapes() {
    let from = doc(&linked());
    let copied = copy(&from, &sel(&["a", "b", "x"]), &STUB).unwrap().unwrap();
    let mut to = doc(&board_of(vec![rect("q", "a1", 900, 900)]));
    let before = text(&to);
    let clip = parse(&copied, to.board(), &mut Rng::seeded(5), &STUB).unwrap();
    let insert = clip.into_insert(20, 20).unwrap();
    let Edit::Insert { elements } = &insert else {
        panic!("not an insert")
    };
    let want: Selection = elements.iter().map(|e| e.id.clone()).collect();
    assert!(to.apply(insert, &STUB).unwrap());
    assert_eq!(to.selection(), &want);
    assert_eq!(to.board().len(), 4);
    assert_eq!(to.history_len(), 1);
    assert!(to.undo(&STUB));
    assert_eq!(text(&to), before, "one undo removes the whole paste");
}

#[test]
fn duplicating_nothing_is_nothing() {
    let d = doc(&linked());
    let none = duplicate(
        &d,
        &Selection::default(),
        &STUB,
        &mut Rng::seeded(5),
        10,
        10,
    );
    assert!(matches!(none, Ok(None)));
}

#[test]
fn duplicate_cascades_from_the_new_selection() {
    let mut d = doc(&linked());
    d.select(sel(&["a"]));
    for step in 1..=2 {
        let edit = duplicate(&d, d.selection(), &STUB, &mut Rng::seeded(step), 10, 10)
            .unwrap()
            .unwrap();
        assert!(d.apply(edit, &STUB).unwrap());
        let only = d.selection().iter().next().unwrap().clone();
        let e = d.board().get(&only).unwrap();
        let placemat_core::board::Kind::Rect(b) = &e.kind else {
            panic!("not a rect")
        };
        let off = i32::try_from(step).unwrap() * 10;
        assert_eq!((b.at.x, b.at.y), (off, off));
    }
    assert_eq!(d.board().len(), 6);
}

#[test]
fn duplicating_a_bound_arrow_with_its_targets_binds_the_copies() {
    let mut d = doc(&linked());
    let edit = duplicate(
        &d,
        &sel(&["a", "b", "x"]),
        &STUB,
        &mut Rng::seeded(5),
        10,
        10,
    )
    .unwrap()
    .unwrap();
    assert!(
        d.apply(edit, &STUB).unwrap(),
        "every binding is valid, so the insert lands"
    );
    assert_eq!(d.selection().len(), 3);
}

#[test]
fn duplicate_on_a_read_only_board_is_refused() {
    let newer = write(&linked()).unwrap().replacen(
        &format!("version={VERSION}"),
        &format!("version={}", VERSION + 1),
        1,
    );
    let d = doc_from_text(&newer);
    let refused = duplicate(&d, &sel(&["a"]), &STUB, &mut Rng::seeded(5), 10, 10);
    assert!(matches!(
        refused,
        Err(PasteError::Write(WriteError::ReadOnly { .. }))
    ));
}

#[test]
fn duplicate_past_the_coordinate_range_is_refused() {
    let d = doc(&linked());
    let refused = duplicate(&d, &sel(&["a"]), &STUB, &mut Rng::seeded(5), 1 << 25, 0);
    assert!(matches!(
        refused,
        Err(PasteError::Edit(EditError::OutOfRange { .. }))
    ));
}

#[test]
fn a_clip_offset_lands_where_asked() {
    let src = board_of(vec![rect("a", "a1", 0, 0)]);
    let clip = parse(
        &write(&src).unwrap(),
        &Board::new(),
        &mut Rng::seeded(5),
        &STUB,
    )
    .unwrap();
    let list = elements(clip, -40, 15);
    let placemat_core::board::Kind::Rect(b) = &list[0].kind else {
        panic!("not a rect")
    };
    assert_eq!((b.at.x, b.at.y), (-40, 15));
}
