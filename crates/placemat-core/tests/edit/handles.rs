//! Handle positions: a box's eight on its outline, line ends, and free arrow ends.

use placemat_core::board::{Board, Boxed, Element, Kind, Path, Point, Size, Text};
use placemat_core::edit::{Handle, OUTLINE_GAP_PX, handle_at, handles};

use crate::board_util::ALL_KINDS;
use crate::util::{STUB, arrow, board_of, bound, doc_from_text, el, free, id, rect};

fn kinds(e: &Element, zoom: f64) -> Vec<Handle> {
    handles(e, &Board::new(), &STUB, zoom)
        .into_iter()
        .map(|(h, _)| h)
        .collect()
}

fn sized(w: i32, h: i32) -> Element {
    el(
        "b",
        "a1",
        Kind::Rect(Boxed::new(Point::new(0, 0), Size::new(w, h))),
    )
}

#[test]
fn a_box_has_eight_handles_on_its_outline() {
    use Handle::{E, N, Ne, Nw, S, Se, Sw, W};
    let want = vec![
        (Nw, (476.0, 116.0)),
        (N, (580.0, 116.0)),
        (Ne, (684.0, 116.0)),
        (E, (684.0, 170.0)),
        (Se, (684.0, 224.0)),
        (S, (580.0, 224.0)),
        (Sw, (476.0, 224.0)),
        (W, (476.0, 170.0)),
    ];
    assert_eq!(
        handles(&rect("a", "a1", 480, 120), &Board::new(), &STUB, 1.0),
        want
    );
}

#[test]
fn the_outline_gap_is_four_screen_pixels_at_any_zoom() {
    let at2 = handles(&rect("a", "a1", 480, 120), &Board::new(), &STUB, 2.0);
    let g = OUTLINE_GAP_PX / 2.0;
    assert_eq!(at2.first(), Some(&(Handle::Nw, (480.0 - g, 120.0 - g))));
    assert_eq!(at2.first(), Some(&(Handle::Nw, (478.0, 118.0))));
    assert!(at2.contains(&(Handle::Se, (682.0, 222.0))));
}

#[test]
fn edge_handles_drop_when_their_side_is_under_24_screen_pixels() {
    use Handle::{E, N, Ne, Nw, S, Se, Sw, W};
    assert_eq!(kinds(&sized(20, 100), 1.0), vec![Nw, Ne, E, Se, Sw, W]);
    assert_eq!(kinds(&sized(200, 100), 0.2), vec![Nw, N, Ne, Se, S, Sw]);
    assert_eq!(kinds(&sized(24, 24), 1.0), vec![Nw, N, Ne, E, Se, S, Sw, W]);
    assert_eq!(kinds(&sized(12, 12), 2.0), vec![Nw, N, Ne, E, Se, S, Sw, W]);
}

#[test]
fn a_box_with_a_negative_size_is_normalised() {
    let body = Boxed::new(Point::new(100, 100), Size::new(-50, -20));
    let e = el("b", "a1", Kind::Ellipse(body));
    let got = handles(&e, &Board::new(), &STUB, 1.0);
    assert_eq!(got.first(), Some(&(Handle::Nw, (46.0, 76.0))));
    assert!(got.contains(&(Handle::N, (75.0, 76.0))));
    assert!(got.contains(&(Handle::Se, (104.0, 104.0))));
    assert_eq!(got.len(), 6, "a 20-unit side drops E and W");
}

#[test]
fn a_line_has_a_handle_on_each_end_and_none_inside() {
    let points = vec![Point::new(0, 0), Point::new(0, 1000), Point::new(-5, 15)];
    let line = el(
        "l",
        "a1",
        Kind::Line(Path::new(Point::new(580, 220), points)),
    );
    let want = vec![
        (Handle::Start, (580.0, 220.0)),
        (Handle::End, (579.5, 221.5)),
    ];
    assert_eq!(handles(&line, &Board::new(), &STUB, 1.0), want);
    assert_eq!(
        handles(&line, &Board::new(), &STUB, 3.0),
        want,
        "ends do not depend on zoom"
    );
    let empty = el("e", "a1", Kind::Line(Path::new(Point::new(0, 0), vec![])));
    assert!(handles(&empty, &Board::new(), &STUB, 1.0).is_empty());
}

#[test]
fn an_arrow_has_a_handle_on_each_end_bound_or_free() {
    let both = arrow("a", "a1", free(120, 340), free(-40, -7));
    let want = vec![
        (Handle::Start, (120.0, 340.0)),
        (Handle::End, (-40.0, -7.0)),
    ];
    assert_eq!(handles(&both, &Board::new(), &STUB, 1.0), want);
    let board = board_of(vec![rect("r", "a1", 0, 0)]);
    let tied = arrow("a", "a2", bound("r", 10_000, 5_000), free(0, 0));
    let want = vec![(Handle::Start, (200.0, 50.0)), (Handle::End, (0.0, 0.0))];
    assert_eq!(handles(&tied, &board, &STUB, 1.0), want);
}

#[test]
fn a_bound_end_has_its_handle_where_the_end_is_drawn() {
    let d = doc_from_text(ALL_KINDS);
    let e = d.board().get(&id("9rLm2xQe")).unwrap();
    let want = vec![
        (Handle::Start, (280.0, 170.0)),
        (Handle::End, (480.0, 170.0)),
    ];
    assert_eq!(handles(e, d.board(), &STUB, 1.0), want);
    let at = handle_at(e, d.board(), &STUB, (482.0, 171.0), 1.0);
    assert_eq!(at, Some(Handle::End));
}

#[test]
fn text_and_freehand_have_no_handles() {
    let note = el(
        "t",
        "a1",
        Kind::Text(Text::new(Point::new(0, 0), "note".to_owned())),
    );
    let pen = el(
        "f",
        "a1",
        Kind::Freedraw(Path::new(Point::new(0, 0), vec![Point::new(0, 0); 2])),
    );
    assert!(handles(&note, &Board::new(), &STUB, 1.0).is_empty());
    assert!(handles(&pen, &Board::new(), &STUB, 1.0).is_empty());
}

#[test]
fn a_press_grabs_a_handle_within_the_hit_margin() {
    let a = rect("a", "a1", 480, 120);
    assert_eq!(
        handle_at(&a, &Board::new(), &STUB, (684.0, 224.0), 1.0),
        Some(Handle::Se)
    );
    assert_eq!(
        handle_at(&a, &Board::new(), &STUB, (688.5, 224.0), 1.0),
        Some(Handle::Se)
    );
    assert_eq!(
        handle_at(&a, &Board::new(), &STUB, (688.6, 224.0), 1.0),
        None
    );
    assert_eq!(
        handle_at(&a, &Board::new(), &STUB, (580.0, 170.0), 1.0),
        None,
        "the body is not a handle"
    );
    // At zoom 2 the corner sits at (682, 222) and the reach halves to 2.25 units.
    assert_eq!(
        handle_at(&a, &Board::new(), &STUB, (684.2, 222.0), 2.0),
        Some(Handle::Se)
    );
    assert_eq!(
        handle_at(&a, &Board::new(), &STUB, (684.3, 222.0), 2.0),
        None
    );
}

#[test]
fn overlapping_handles_go_to_the_nearest_centre() {
    let points = vec![Point::new(0, 0), Point::new(16, 0)];
    let short = el("s", "a1", Kind::Line(Path::new(Point::new(0, 0), points)));
    assert_eq!(
        handle_at(&short, &Board::new(), &STUB, (1.2, 0.0), 1.0),
        Some(Handle::End)
    );
    assert_eq!(
        handle_at(&short, &Board::new(), &STUB, (0.8, 0.0), 1.0),
        Some(Handle::Start),
        "a tie keeps the handle declared first"
    );
}
