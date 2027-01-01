//! The text editor's pure parts: where the overlay sits, what a session opens with and what
//! ending it does.

use crate::refusals::CAPS;
use placemat_app::viewer::text_edit::{
    Anchor, Ending, Hidden, Placement, ending, kit_row_width, land, overlay_rect, past_rows,
    session_start, text_banner, wrap_box_px, wrapped_rect,
};
use placemat_core::board::{
    Align, Arrow, ArrowEnd, Board, Boxed, Element, ElementId, FontFamily, Kind, LABEL_FONT, Path,
    Point, Seed, Size, TEXT_LINE_CHARS_MAX, Text, ZKey, check_text, load, write,
};
use placemat_core::edit::{Document, Edit, EditError, TextTarget};
use placemat_core::scene::{Camera, FixedAdvance, Scene, wrapped_label};

const M: FixedAdvance = FixedAdvance::new(0.6, 1.25);

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

fn el(id: &str, z: &str, kind: Kind) -> Element {
    Element::new(
        ElementId::new(id).unwrap(),
        Seed::new(1).unwrap(),
        ZKey::new(z).unwrap(),
        kind,
    )
}

fn at_corner(x: f64, y: f64, size: f32) -> Placement {
    Placement::new((x, y), Anchor::TopLeft, FontFamily::Normal, size)
}

/// t1: "hello" in Normal at size 30, at (10, 20).
fn text_board() -> Board {
    let mut t = Text::new(Point::new(10, 20), "hello".to_owned());
    t.font.family = FontFamily::Normal;
    t.font.size = 300;
    let mut board = Board::new();
    board.insert(el("t1", "a1", Kind::Text(t))).unwrap();
    board
}

#[test]
fn a_wrap_width_scales_with_the_type_and_keeps_the_kits_margin() {
    assert!(close(wrap_box_px(198.0, 20.0, 20.0), 208.0));
    assert!(close(wrap_box_px(198.0, 4.0, 20.0), 49.6));
    assert!(close(wrap_box_px(198.0, 256.0, 20.0), 2544.4));
}

#[test]
fn a_free_text_sits_at_its_corner_at_the_canvas_size() {
    let r = overlay_rect(
        "abcd",
        at_corner(10.0, 20.0, 20.0),
        Camera::new((0.0, 0.0), 1.5),
        1.0,
        &M,
    );
    assert!(
        close(r.font_px, 30.0) && close(r.line_height, 37.5),
        "{r:?}"
    );
    assert!(close(r.left, 15.0) && close(r.top, 30.0), "{r:?}");
    // Four chars at 0.6 em of 30 px, then the caret, one device pixel and the kit's 10 px
    // scroll margin.
    assert!(
        close(r.width, 72.0 + 1.0 + 1.0 + 10.0) && close(r.height, 37.5),
        "{r:?}"
    );
}

#[test]
fn the_overlay_follows_the_camera_origin() {
    let r = overlay_rect(
        "a",
        at_corner(10.0, 20.0, 20.0),
        Camera::new((-100.0, 50.0), 1.5),
        1.0,
        &M,
    );
    assert!(close(r.left, 165.0) && close(r.top, -45.0), "{r:?}");
}

#[test]
fn width_follows_the_widest_line_and_height_the_line_count() {
    let r = overlay_rect(
        "ab\nabcdef",
        at_corner(0.0, 0.0, 20.0),
        Camera::new((0.0, 0.0), 1.5),
        1.0,
        &M,
    );
    assert!(
        close(r.width, 108.0 + 2.0 + 10.0) && close(r.height, 75.0),
        "{r:?}"
    );
}

#[test]
fn empty_text_keeps_one_line_and_room_for_the_caret() {
    let r = overlay_rect(
        "",
        at_corner(0.0, 0.0, 20.0),
        Camera::new((0.0, 0.0), 1.0),
        2.0,
        &M,
    );
    assert!(close(r.width, 11.5) && close(r.height, 25.0), "{r:?}");
}

#[test]
fn a_centred_block_puts_its_middle_on_the_anchor() {
    let p = Placement::new((100.0, 50.0), Anchor::Centre, FontFamily::Hand, 20.0);
    let r = overlay_rect("abcd", p, Camera::new((0.0, 0.0), 1.0), 1.0, &M);
    assert!(
        close(r.left, 76.0) && close(r.top, 37.5) && close(r.width, 60.0),
        "{r:?}"
    );
}

#[test]
fn a_centred_block_painted_at_another_width_keeps_its_painted_middle_on_the_anchor() {
    let p = Placement::new((100.0, 50.0), Anchor::Centre, FontFamily::Hand, 20.0)
        .aligned(Align::Center);
    let camera = Camera::new((0.0, 0.0), 1.0);
    // Measured 48 wide: from 76 to 124.
    let r = overlay_rect("abcd", p, camera, 1.0, &M);
    let narrow = r.painted(20.0, p, camera, 1.0);
    assert!(
        close(narrow.left, 90.0) && close(narrow.width, 60.0),
        "the measured room stays, moved with the text: {narrow:?}"
    );
    let wide = r.painted(68.0, p, camera, 1.0);
    assert!(
        close(wide.left, 66.0) && close(wide.width, 80.0),
        "the box grows to the painted text: {wide:?}"
    );
    assert_eq!(r.painted(48.0, p, camera, 1.0), r);
}

#[test]
fn a_free_text_painted_at_another_width_opens_where_its_alignment_paints_it() {
    let camera = Camera::new((0.0, 0.0), 1.0);
    // Measured 48 wide: from 10 to 58. Painted narrower, then wider.
    for (align, narrow, wide) in [
        (Align::Left, 10.0, 10.0),
        (Align::Center, 24.0, 0.0),
        (Align::Right, 38.0, -10.0),
    ] {
        let p = at_corner(10.0, 20.0, 20.0).aligned(align);
        let r = overlay_rect("abcd", p, camera, 1.0, &M);
        for (painted, left, width) in [(20.0, narrow, 60.0), (68.0, wide, 80.0)] {
            let got = r.painted(painted, p, camera, 1.0);
            assert!(close(got.left, left), "{align:?} at {painted}: {got:?}");
            assert!(close(got.top, 20.0) && close(got.width, width), "{got:?}");
        }
    }
}

#[test]
fn a_right_aligned_text_past_the_largest_size_opens_at_its_blocks_right_edge() {
    // Laid out 48 wide at 20, so 960 on screen at zoom 20, where the type stops at 256 px.
    let camera = Camera::new((0.0, 0.0), 20.0);
    let p = at_corner(0.0, 0.0, 20.0).aligned(Align::Right);
    let r = overlay_rect("abcd", p, camera, 1.0, &M);
    let got = r.painted(600.0, p, camera, 1.0);
    assert!(
        close(got.font_px, 256.0) && (got.left - 360.0).abs() < 0.01,
        "{got:?}"
    );
}

#[test]
fn a_session_takes_its_texts_alignment() {
    let mut board = Board::new();
    let mut t = Text::new(Point::new(0, 0), "hello".to_owned());
    t.font.align = Align::Right;
    board.insert(el("t1", "a1", Kind::Text(t))).unwrap();
    let b = Boxed::new(Point::new(0, 100), Size::new(200, 100));
    board.insert(el("r1", "a2", Kind::Rect(b))).unwrap();
    for (i, align) in [("t1", Align::Right), ("r1", Align::Center)] {
        let target = TextTarget::Element(ElementId::new(i).unwrap());
        let start = session_start(&board, &target, &M).unwrap();
        assert_eq!(start.placement.align, align, "{i}");
    }
}

#[test]
fn text_too_small_to_paint_shows_at_four_pixels_and_huge_text_clamps() {
    let small = overlay_rect(
        "a",
        at_corner(0.0, 0.0, 20.0),
        Camera::new((0.0, 0.0), 0.1),
        1.0,
        &M,
    );
    assert!(
        close(small.font_px, 4.0) && close(small.line_height, 5.0),
        "{small:?}"
    );
    let big = overlay_rect(
        "a",
        at_corner(0.0, 0.0, 100.0),
        Camera::new((0.0, 0.0), 30.0),
        1.0,
        &M,
    );
    assert!(close(big.font_px, 256.0), "{big:?}");
}

#[test]
fn a_free_text_opens_with_its_content_at_its_corner_and_hides_itself() {
    let id = ElementId::new("t1").unwrap();
    let s = session_start(&text_board(), &TextTarget::Element(id.clone()), &M).unwrap();
    assert_eq!(s.text, "hello");
    assert_eq!(s.placement, at_corner(10.0, 20.0, 30.0));
    assert_eq!(s.hidden, Some(Hidden::Element(id)));
    assert_eq!(s.name, "Edit text");
}

#[test]
fn a_new_text_opens_empty_at_its_draft_corner_and_hides_nothing() {
    let draft = el(
        "n1",
        "a2",
        Kind::Text(Text::new(Point::new(-5, 7), String::new())),
    );
    let s = session_start(&Board::new(), &TextTarget::New(Box::new(draft)), &M).unwrap();
    assert_eq!(s.text, "");
    assert_eq!(
        s.placement,
        Placement::new((-5.0, 7.0), Anchor::TopLeft, FontFamily::Hand, 20.0)
    );
    assert_eq!(s.hidden, None);
}

#[test]
fn a_missing_element_opens_nothing() {
    let gone = TextTarget::Element(ElementId::new("gone").unwrap());
    assert!(session_start(&Board::new(), &gone, &M).is_none());
}

fn doc(board: &Board) -> Document {
    let loaded = load(write(board).unwrap().as_bytes()).unwrap();
    let scene = Scene::build(&loaded.board, &M);
    Document::new(loaded, scene)
}

#[test]
fn a_cap_refusal_names_the_caps() {
    let long = "x".repeat(TEXT_LINE_CHARS_MAX + 1);
    assert_eq!(
        text_banner(&EditError::Limit(check_text(&long).unwrap_err())),
        CAPS
    );
    assert_eq!(
        text_banner(&EditError::ReadOnly),
        "Could not change the text"
    );
}

#[test]
fn ending_a_session_applies_skips_refuses_or_finds_it_gone() {
    let d = doc(&text_board());
    let t1 = ElementId::new("t1").unwrap();
    let edit = Edit::SetText {
        id: t1.clone(),
        text: "bye".to_owned(),
    };
    assert_eq!(
        ending(&d, &TextTarget::Element(t1), "hello", "bye"),
        Ending::Apply(edit)
    );
    let gone = TextTarget::Element(ElementId::new("nope").unwrap());
    assert_eq!(ending(&d, &gone, "hello", "bye"), Ending::Gone);
    let draft = el(
        "n1",
        "a2",
        Kind::Text(Text::new(Point::new(0, 0), String::new())),
    );
    let new = TextTarget::New(Box::new(draft));
    assert_eq!(ending(&d, &new, "", " \n "), Ending::Nothing);
    let long = "x".repeat(TEXT_LINE_CHARS_MAX + 1);
    assert_eq!(ending(&d, &new, "", &long), Ending::Refused(CAPS.into()));
}

#[test]
fn an_element_past_the_caps_is_refused_when_it_lands() {
    let mut d = doc(&text_board());
    let before = write(d.board()).unwrap();
    let t1 = ElementId::new("t1").unwrap();
    let long = "x".repeat(TEXT_LINE_CHARS_MAX + 1);
    let Ending::Apply(edit) = ending(&d, &TextTarget::Element(t1.clone()), "hello", &long) else {
        panic!("an element's SetText is checked only when it lands");
    };
    assert_eq!(land(&mut d, edit, &M), Err(CAPS.into()));
    assert_eq!(write(d.board()).unwrap(), before);
    let edit = Edit::SetText {
        id: t1,
        text: "bye".to_owned(),
    };
    assert_eq!(land(&mut d, edit, &M), Ok(true));
}

fn near(a: (f64, f64), b: (f64, f64)) -> bool {
    (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3
}

fn labelled_board() -> Board {
    let mut b = Boxed::new(Point::new(0, 100), Size::new(200, 100));
    b.label = Some("Hi".to_owned());
    let a = Arrow::new(
        ArrowEnd::Free(Point::new(0, 0)),
        ArrowEnd::Free(Point::new(300, 100)),
    );
    let mut board = Board::new();
    board.insert(el("r1", "a1", Kind::Rect(b))).unwrap();
    board
        .insert(el(
            "e1",
            "a2",
            Kind::Ellipse(Boxed::new(Point::new(400, 0), Size::new(100, 60))),
        ))
        .unwrap();
    board.insert(el("x1", "a3", Kind::Arrow(a))).unwrap();
    board
        .insert(el(
            "l1",
            "a4",
            Kind::Line(Path::new(
                Point::new(0, 0),
                vec![Point::new(0, 0), Point::new(10, 10)],
            )),
        ))
        .unwrap();
    board
}

#[test]
fn a_box_label_opens_centred_on_the_box_and_hides_only_the_label() {
    let id = ElementId::new("r1").unwrap();
    let s = session_start(&labelled_board(), &TextTarget::Element(id.clone()), &M).unwrap();
    assert_eq!(s.text, "Hi");
    assert!(near(s.placement.at, (100.0, 150.0)), "{:?}", s.placement);
    assert_eq!(s.placement.anchor, Anchor::Centre);
    assert_eq!(s.placement.family, LABEL_FONT.family);
    assert!(close(
        s.placement.world_size,
        f32::from(LABEL_FONT.size) / 10.0
    ));
    assert_eq!(s.hidden, Some(Hidden::Label(id)));
    assert_eq!(s.name, "Label of rectangle");
}

#[test]
fn an_unlabelled_shape_opens_empty_and_an_arrow_centres_on_its_shaft() {
    let board = labelled_board();
    let e1 = session_start(
        &board,
        &TextTarget::Element(ElementId::new("e1").unwrap()),
        &M,
    )
    .unwrap();
    assert_eq!((e1.text.as_str(), e1.name), ("", "Label of ellipse"));
    assert!(near(e1.placement.at, (450.0, 30.0)), "{:?}", e1.placement);
    let x1 = session_start(
        &board,
        &TextTarget::Element(ElementId::new("x1").unwrap()),
        &M,
    )
    .unwrap();
    assert_eq!(x1.name, "Label of arrow");
    assert!(near(x1.placement.at, (150.0, 50.0)), "{:?}", x1.placement);
    assert!(
        session_start(
            &board,
            &TextTarget::Element(ElementId::new("l1").unwrap()),
            &M
        )
        .is_none()
    );
}

#[test]
fn a_text_left_as_it_opened_does_nothing_unless_its_element_is_gone() {
    let d = doc(&text_board());
    let t1 = TextTarget::Element(ElementId::new("t1").unwrap());
    for text in ["", "  ", "a\rb", "hello"] {
        assert_eq!(ending(&d, &t1, text, text), Ending::Nothing, "{text:?}");
    }
    let long = "x".repeat(TEXT_LINE_CHARS_MAX + 1);
    assert_eq!(ending(&d, &t1, &long, &long), Ending::Nothing);
    assert!(
        matches!(ending(&d, &t1, "hello", ""), Ending::Apply(_)),
        "emptying a text is an edit"
    );
    let gone = TextTarget::Element(ElementId::new("nope").unwrap());
    assert_eq!(ending(&d, &gone, "bye", "bye"), Ending::Gone);
}

#[test]
fn a_wrapped_label_is_boxed_at_cores_width_and_centred_by_its_rows() {
    let size = Size::new(200, 100);
    let r1 = el("r1", "a1", Kind::Rect(Boxed::new(Point::new(0, 0), size)));
    let label = wrapped_label(&r1, "Validates the token", &M).unwrap();
    let rows: Vec<&str> = label.rows.iter().map(|r| r.text.as_str()).collect();
    assert_eq!(rows, ["Validates the", "token"]);
    let p = Placement::new((100.0, 50.0), Anchor::Centre, FontFamily::Hand, 20.0)
        .aligned(Align::Center);
    // "Validates the" measures 156; a platform may paint it at another width.
    for (painted, left) in [(156.0, 22.0), (120.0, 40.0)] {
        let r = wrapped_rect(&label, painted, p, Camera::new((0.0, 0.0), 1.0), &M);
        assert!(close(r.left, left) && close(r.top, 25.0), "{r:?}");
        assert!(
            close(r.width, label.width + 10.0) && close(r.height, 50.0),
            "{r:?}"
        );
    }
    // At zoom 0.1 the type would be 2 px and is held at 4, so the width follows the type.
    let r = wrapped_rect(&label, 31.2, p, Camera::new((0.0, 0.0), 0.1), &M);
    assert!(
        close(r.font_px, 4.0) && close(r.width, label.width * 0.2 + 10.0),
        "{r:?}"
    );
    assert!(close(r.left, 10.0 - 15.6) && close(r.top, 0.0), "{r:?}");
}

#[test]
fn a_press_is_past_the_rows_only_after_the_caret() {
    assert!(!past_rows(110.0, 10.0, 100.0));
    assert!(!past_rows(111.0, 10.0, 100.0));
    assert!(past_rows(111.5, 10.0, 100.0));
    assert!(!past_rows(5.0, 10.0, 100.0));
}

/// Every character 12 wide, so a tab stop every 24.
#[test]
fn a_tab_runs_to_the_next_stop_in_the_kits_rows() {
    let width = |s: &str| s.chars().count() as f32 * 12.0;
    for (row, want) in [
        ("", 0.0),
        ("abc", 36.0),
        ("abc\td", 60.0),
        ("\t\tx", 60.0),
        ("ab\tab\tab\tab\t", 192.0),
    ] {
        assert!(close(kit_row_width(row, width), want), "{row:?}");
    }
    // Six advances of 6.6 can sum to just under the third stop of 13.2.
    let short = |s: &str| s.len() as f32 * 6.6 - if s.len() > 1 { 0.001 } else { 0.0 };
    assert!(close(kit_row_width("aaaaaa\t", short), 52.8));
}
