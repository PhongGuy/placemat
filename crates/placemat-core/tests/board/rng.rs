//! Fresh ids: a draw skips ids the board holds, unknown nodes keyed by them, and ids already
//! drawn in the same batch.

use std::collections::BTreeSet;

use placemat_core::board::{
    Board, Boxed, Element, ElementId, Kind, Point, Rng, Seed, Size, VERSION, ZKey, load,
};

/// The first id a generator seeded with `seed` draws on an empty board.
fn first(seed: u64) -> ElementId {
    Rng::seeded(seed).element_id(&Board::new())
}

fn holding(taken: &ElementId) -> Board {
    let mut b = Board::new();
    let kind = Kind::Rect(Boxed::new(Point::new(0, 0), Size::new(1, 1)));
    let e = Element::new(
        taken.clone(),
        Seed::new(1).unwrap(),
        ZKey::new("a1").unwrap(),
        kind,
    );
    b.insert(e).unwrap();
    b
}

#[test]
fn with_nothing_drawn_the_batch_draw_matches_the_plain_one() {
    let board = holding(&first(3));
    assert_eq!(
        Rng::seeded(9).element_id(&board),
        Rng::seeded(9).element_id_avoiding(&board, &BTreeSet::new())
    );
}

#[test]
fn a_draw_skips_an_id_drawn_earlier_in_the_batch() {
    let taken = first(7);
    let drawn = BTreeSet::from([taken.clone()]);
    let next = Rng::seeded(7).element_id_avoiding(&Board::new(), &drawn);
    assert_ne!(next, taken);
}

#[test]
fn a_draw_skips_an_id_the_board_holds() {
    let taken = first(7);
    let next = Rng::seeded(7).element_id_avoiding(&holding(&taken), &BTreeSet::new());
    assert_ne!(next, taken);
}

#[test]
fn a_draw_skips_an_unknown_node_keyed_by_that_id() {
    let taken = first(7);
    let text = format!(
        "placemat-board version={VERSION}\n\nwidget \"{}\" {{\n    x 1\n}}\n",
        taken.as_str()
    );
    let board = load(text.as_bytes()).unwrap().board;
    assert!(board.contains_id(taken.as_str()));
    let next = Rng::seeded(7).element_id_avoiding(&board, &BTreeSet::new());
    assert_ne!(next, taken);
}

#[test]
fn a_batch_of_draws_never_repeats() {
    let mut rng = Rng::seeded(1);
    let board = Board::new();
    let mut drawn = BTreeSet::new();
    for _ in 0..1000 {
        let id = rng.element_id_avoiding(&board, &drawn);
        assert!(drawn.insert(id), "a draw repeated");
    }
}
