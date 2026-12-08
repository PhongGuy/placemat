//! Paste placement and the words a refused paste shows.

use placemat_app::viewer::clipboard::{
    NOT_SHAPES, Pastes, READ_ONLY, TOO_FAR, TOO_LARGE, TOO_LARGE_TO_PASTE, copy_notice,
    duplicate_step, paste_notice, paste_offset, placement, step,
};
use placemat_core::board::{
    Board, Boxed, Element, ElementId, Kind, LoadError, Point, Rng, Seed, Size, Text, VERSION,
    WriteError, ZKey, load, write,
};
use placemat_core::edit::clip::{PasteError, duplicate, parse};
use placemat_core::edit::{Document, Selection};
use placemat_core::scene::{Camera, FixedAdvance, Rect, Scene};

const MEASURE: FixedAdvance = FixedAdvance::new(0.6, 1.25);

#[test]
fn the_same_text_steps_further_and_new_text_starts_over() {
    let mut p = Pastes::default();
    assert_eq!(p.next("a"), 1);
    assert_eq!(p.next("a"), 2);
    assert_eq!(p.next("a"), 3);
    assert_eq!(p.next("b"), 1);
    assert_eq!(p.next("a"), 1);
}

#[test]
fn texts_of_one_length_but_different_content_start_over() {
    let mut p = Pastes::default();
    assert_eq!(p.next("ab"), 1);
    assert_eq!(p.next("ba"), 1);
    assert_eq!(p.next("ba"), 2);
}

#[test]
fn a_step_is_twenty_screen_pixels_and_never_below_one_unit() {
    assert_eq!(step(1.0), 20);
    assert_eq!(step(2.0), 10);
    assert_eq!(step(0.5), 40);
    assert_eq!(step(100.0), 1);
}

#[test]
fn a_paste_still_in_view_lands_n_steps_from_its_source() {
    let view = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let shapes = Rect::new(100.0, 100.0, 300.0, 200.0);
    assert_eq!(placement(shapes, 1, 20, view), (20, 20));
    assert_eq!(placement(shapes, 2, 20, view), (40, 40));
}

#[test]
fn a_paste_that_would_land_out_of_view_is_centred_in_it() {
    let view = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let far = Rect::new(5000.0, 5000.0, 5200.0, 5100.0);
    // Shapes centre (5100, 5050) moves to the view centre (500, 400).
    assert_eq!(placement(far, 1, 20, view), (-4600, -4650));
}

#[test]
fn garbage_and_an_empty_board_say_the_clipboard_holds_no_shapes() {
    let onto = Board::new();
    let garbage = parse("hello", &onto, &mut Rng::seeded(1), &MEASURE).unwrap_err();
    assert_eq!(paste_notice(&garbage), NOT_SHAPES);
    let empty = format!("placemat-board version={VERSION}\n");
    let empty = parse(&empty, &onto, &mut Rng::seeded(1), &MEASURE).unwrap_err();
    assert_eq!(paste_notice(&empty), NOT_SHAPES);
}

#[test]
fn a_newer_board_names_its_version() {
    let found = VERSION + 1;
    let text = format!("placemat-board version={found}\n");
    let err = parse(&text, &Board::new(), &mut Rng::seeded(1), &MEASURE).unwrap_err();
    assert_eq!(
        paste_notice(&err),
        format!(
            "Those shapes come from a newer Placemat (board version {found}), so they cannot be pasted"
        )
    );
}

#[test]
fn a_duplicate_past_the_coordinate_range_says_too_far() {
    let mut board = Board::new();
    let kind = Kind::Rect(Boxed::new(Point::new(0, 0), Size::new(10, 10)));
    let id = ElementId::new("a").unwrap();
    board
        .insert(Element::new(
            id.clone(),
            Seed::new(1).unwrap(),
            ZKey::new("a1").unwrap(),
            kind,
        ))
        .unwrap();
    let loaded = load(write(&board).unwrap().as_bytes()).unwrap();
    let scene = Scene::build(&loaded.board, &MEASURE);
    let doc = Document::new(loaded, scene);
    let ids: Selection = [id].into_iter().collect();
    let err = duplicate(&doc, &ids, &MEASURE, &mut Rng::seeded(1), 1 << 25, 0).unwrap_err();
    assert_eq!(paste_notice(&err), TOO_FAR);
}

#[test]
fn a_duplicate_on_a_read_only_board_says_read_only() {
    let mut board = Board::new();
    let kind = Kind::Rect(Boxed::new(Point::new(0, 0), Size::new(10, 10)));
    let id = ElementId::new("a").unwrap();
    board
        .insert(Element::new(
            id.clone(),
            Seed::new(1).unwrap(),
            ZKey::new("a1").unwrap(),
            kind,
        ))
        .unwrap();
    let newer = write(&board).unwrap().replacen(
        &format!("version={VERSION}"),
        &format!("version={}", VERSION + 1),
        1,
    );
    let loaded = load(newer.as_bytes()).unwrap();
    let scene = Scene::build(&loaded.board, &MEASURE);
    let doc = Document::new(loaded, scene);
    let ids: Selection = [id].into_iter().collect();
    let err = duplicate(&doc, &ids, &MEASURE, &mut Rng::seeded(1), 20, 20).unwrap_err();
    assert!(matches!(err, PasteError::Write(_)), "{err:?}");
    assert_eq!(paste_notice(&err), READ_ONLY);
}

#[test]
fn a_board_over_a_limit_says_too_large_not_no_shapes() {
    let mut board = Board::new();
    let id = ElementId::new("t").unwrap();
    let text = Kind::Text(Text::new(Point::new(0, 0), "hello".to_owned()));
    board
        .insert(Element::new(
            id,
            Seed::new(1).unwrap(),
            ZKey::new("a1").unwrap(),
            text,
        ))
        .unwrap();
    // One label past the per-string limit is a board the loader refuses as over a limit.
    let long = write(&board)
        .unwrap()
        .replacen("hello", &"x".repeat(70_000), 1);
    let onto = Board::new();
    let err = parse(&long, &onto, &mut Rng::seeded(1), &MEASURE).unwrap_err();
    assert!(
        matches!(err, PasteError::NotABoard(LoadError::OverLimit { .. })),
        "{err:?}"
    );
    assert_eq!(paste_notice(&err), TOO_LARGE_TO_PASTE);
    // Text past the hard byte cap is refused before it is read at all.
    let huge = "x".repeat(17 << 20);
    let err = parse(&huge, &onto, &mut Rng::seeded(1), &MEASURE).unwrap_err();
    assert!(
        matches!(err, PasteError::NotABoard(LoadError::TooLarge)),
        "{err:?}"
    );
    assert_eq!(paste_notice(&err), TOO_LARGE_TO_PASTE);
}

#[test]
fn a_copy_refusal_has_its_words() {
    assert_eq!(copy_notice(&WriteError::TooLarge { bytes: 1 }), TOO_LARGE);
    assert_eq!(
        copy_notice(&WriteError::ReadOnly { found: VERSION + 1 }),
        READ_ONLY
    );
}

#[test]
fn before_the_first_frame_a_paste_steps_twenty_units_and_never_centres() {
    let far = Rect::new(5000.0, 5000.0, 5200.0, 5100.0);
    assert_eq!(paste_offset(far, 1, None), (20, 20));
    assert_eq!(paste_offset(far, 3, None), (60, 60));
}

#[test]
fn with_a_camera_the_offset_is_the_placement_in_its_view() {
    let shapes = Rect::new(100.0, 100.0, 300.0, 200.0);
    let camera = Camera::new((0.0, 0.0), 2.0);
    let viewport = (1000.0, 800.0);
    assert_eq!(
        paste_offset(shapes, 2, Some((camera, viewport))),
        placement(shapes, 2, step(2.0), camera.view(viewport))
    );
    assert_eq!(paste_offset(shapes, 2, Some((camera, viewport))), (20, 20));
}

#[test]
fn a_duplicate_steps_twenty_pixels_at_the_camera_zoom_or_twenty_units_before_a_frame() {
    assert_eq!(duplicate_step(None), 20);
    let camera = Camera::new((0.0, 0.0), 2.0);
    assert_eq!(duplicate_step(Some((camera, (1000.0, 800.0)))), 10);
}
