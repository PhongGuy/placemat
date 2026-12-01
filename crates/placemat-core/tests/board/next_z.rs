//! Paint keys for new elements: the head-encoded successor and the board's next key.

use placemat_core::board::{Board, Boxed, Element, Kind, Limit, Point, Size, ZKey, load, write};

use crate::util::el;

/// A small rectangle painted at key `k`.
fn rect(i: &str, k: &str) -> Element {
    el(
        i,
        1,
        k,
        Kind::Rect(Boxed::new(Point::new(0, 0), Size::new(10, 10))),
    )
}

fn board_of(elements: Vec<Element>) -> Board {
    let mut b = Board::new();
    for e in elements {
        b.insert(e).unwrap();
    }
    b
}

fn key(s: &str) -> ZKey {
    ZKey::new(s).unwrap()
}

fn after(s: &str) -> String {
    key(s).after().unwrap().as_str().to_owned()
}

#[test]
fn the_first_key_is_a1() {
    assert_eq!(ZKey::first().as_str(), "a1");
}

#[test]
fn after_counts_up_in_base62_and_carries_into_the_next_head() {
    assert_eq!(after("a1"), "a2");
    assert_eq!(after("a9"), "aA");
    assert_eq!(after("aZ"), "aa");
    assert_eq!(after("az"), "b01");
    assert_eq!(after("b0z"), "b11"); // b10 ends in 0 and is skipped
    assert_eq!(after("bzz"), "c001");
}

#[test]
fn after_pads_a_short_key_and_drops_trailing_characters() {
    assert_eq!(after("b"), "b01");
    assert_eq!(after("c1"), "c101");
    assert_eq!(after("a1zzz"), "a2");
}

#[test]
fn a_key_below_the_heads_is_followed_by_a1() {
    assert_eq!(after("1"), "a1");
    assert_eq!(after("Zzzz"), "a1");
}

#[test]
fn head_z_overflows_by_appending_and_stops_at_64_characters() {
    let full = format!("z{}", "z".repeat(26));
    assert_eq!(after(&full), format!("{full}1"));
    let longest = "z".repeat(64);
    assert_eq!(key(&longest).after(), None);
}

#[test]
fn ten_thousand_successors_rise_stay_valid_and_short() {
    let mut k = ZKey::first();
    for _ in 0..10_000 {
        let next = k.after().unwrap();
        assert!(next > k, "{} !> {}", next.as_str(), k.as_str());
        assert!(ZKey::new(next.as_str()).is_some());
        assert!(next.as_str().len() <= 4, "{}", next.as_str());
        k = next;
    }
}

#[test]
fn after_is_greater_for_odd_inputs() {
    for s in ["a1zzz", "b", "c1", "Zzzz", "y1", "zA", "a1a1a1"] {
        let k = key(s);
        assert!(k.after().unwrap() > k, "{s}");
    }
}

#[test]
fn next_z_on_an_empty_board_is_first() {
    assert_eq!(Board::new().next_z().unwrap().as_str(), "a1");
}

#[test]
fn next_z_follows_the_highest_key() {
    let b = board_of(vec![rect("p", "a5"), rect("q", "a2")]);
    assert_eq!(b.next_z().unwrap().as_str(), "a6");
}

#[test]
fn next_z_ignores_a_malformed_key() {
    let text = write(&board_of(vec![rect("m", "a1")]))
        .unwrap()
        .replacen("z \"a1\"", "z \"a0\"", 1);
    let loaded = load(text.as_bytes()).unwrap();
    assert!(loaded.board.elements().all(|e| !e.z.is_valid()));
    assert_eq!(loaded.board.next_z().unwrap().as_str(), "a1");
}

#[test]
fn next_z_refuses_when_no_key_fits() {
    let b = board_of(vec![rect("h", &"z".repeat(64))]);
    let err = b.next_z().unwrap_err();
    assert_eq!(err.limit, Limit::Order);
}

#[test]
fn the_order_limit_names_itself_in_text() {
    let b = board_of(vec![rect("h", &"z".repeat(64))]);
    let err = b.next_z().unwrap_err();
    assert_eq!(err.to_string(), "board order limit reached");
    assert_eq!(Limit::Range.as_str(), "range");
    assert_eq!(Limit::Elements.as_str(), "elements");
    assert_eq!(Limit::UnknownBytesTotal.as_str(), "unknown_bytes_total");
}
