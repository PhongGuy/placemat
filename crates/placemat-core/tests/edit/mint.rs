//! The id, seed and paint key a tool gives a new element, in the order the rng is drawn.

use placemat_core::board::{Board, Boxed, Element, Kind, Limit, Point, Rng, Size, Text, ZKey};
use placemat_core::edit::{Effect, TextTarget, ToolKind};

use crate::create::{apply, empty, feed, left, only, tools, up};
use crate::util::{STUB, board_of, doc, el};

/// What the seeded rng of `tools()` gives the first element on an empty board.
fn first(kind: Kind) -> Element {
    let mut rng = Rng::seeded(7);
    let id = rng.element_id(&Board::new());
    let seed = rng.seed();
    Element::new(id, seed, ZKey::first(), kind)
}

#[test]
fn a_clicked_box_draws_its_id_then_its_seed() {
    let (mut t, mut d) = (tools(), empty());
    let picked = t.set(ToolKind::Rect, &d);
    apply(&mut d, &picked);
    feed(&mut t, &mut d, left(300.0, 200.0), 1.0);
    feed(&mut t, &mut d, up(300.0, 200.0), 1.0);
    let body = Boxed::new(Point::new(250, 150), Size::new(100, 100));
    assert_eq!(only(&d), first(Kind::Rect(body)));
}

#[test]
fn a_new_text_draws_its_id_then_its_seed() {
    let (mut t, mut d) = (tools(), empty());
    let picked = t.set(ToolKind::Text, &d);
    apply(&mut d, &picked);
    let effect = t.pointer(&d, left(5.4, 6.6), 1.0, &STUB);
    let Effect::EditText(TextTarget::New(draft)) = effect else {
        panic!("the press did not open a new text");
    };
    let body = Text::new(Point::new(5, 7), String::new());
    assert_eq!(*draft, first(Kind::Text(body)));
}

#[test]
fn a_board_with_no_key_left_refuses_both_before_the_rng_moves() {
    let top = Kind::Rect(Boxed::new(Point::new(0, 0), Size::new(10, 10)));
    let full = board_of(vec![el("h", &"z".repeat(64), top)]);
    for tool in [ToolKind::Rect, ToolKind::Text] {
        let (mut t, mut d) = (tools(), doc(&full));
        let picked = t.set(tool, &d);
        apply(&mut d, &picked);
        let effect = t.pointer(&d, left(300.0, 200.0), 1.0, &STUB);
        let Effect::Refused(reached) = effect else {
            panic!("{tool:?}: the press was not refused");
        };
        assert_eq!(reached.limit, Limit::Order, "{tool:?}");
        // The next element still gets the rng's first draws.
        let (mut next, mut clean) = (t, empty());
        let picked = next.set(ToolKind::Rect, &clean);
        apply(&mut clean, &picked);
        feed(&mut next, &mut clean, left(300.0, 200.0), 1.0);
        feed(&mut next, &mut clean, up(300.0, 200.0), 1.0);
        let body = Boxed::new(Point::new(250, 150), Size::new(100, 100));
        assert_eq!(only(&clean), first(Kind::Rect(body)), "{tool:?}");
    }
}
