//! The text tool and the open-editor effect: a click, a double-click, Enter; none read-only.

use placemat_core::board::{Boxed, Element, Kind, Limit, Path, Point, Size, Stroke, Text, write};
use placemat_core::edit::{Document, Effect, TextTarget, ToolKind};

use crate::create::{empty, feed, left, tools, up};
use crate::util::{STUB, arrow, board_of, doc, doc_from_text, el, filled, free, id, rect, sel};

/// A text, a filled box, an arrow, a line, three unfilled boxes (one holding a text), and
/// two overlapping unfilled rectangles, apart from one another.
fn mixed() -> Document {
    let note = el(
        "tx",
        "a1",
        Kind::Text(Text::new(Point::new(0, 0), "note".to_owned())),
    );
    let line = el(
        "ln",
        "a4",
        Kind::Line(Path::new(
            Point::new(0, 600),
            vec![Point::new(0, 0), Point::new(2000, 0)],
        )),
    );
    let unfilled = |i: &str, z: &str, at: (i32, i32), kind: fn(Boxed) -> Kind| {
        el(
            i,
            z,
            kind(Boxed::new(Point::new(at.0, at.1), Size::new(200, 100))),
        )
    };
    let inner = el(
        "in",
        "a8",
        Kind::Text(Text::new(Point::new(620, 20), "hi".to_owned())),
    );
    doc(&board_of(vec![
        note,
        filled("bx", "a2", 300, 0),
        arrow("ar", "a3", free(0, 300), free(200, 300)),
        line,
        unfilled("ub", "a5", (600, 0), Kind::Rect),
        unfilled("ue", "a6", (900, 0), Kind::Ellipse),
        unfilled("ud", "a7", (1200, 0), Kind::Diamond),
        inner,
        unfilled("lowbox", "a9", (0, 800), Kind::Rect),
        unfilled("topbox", "aA", (100, 850), Kind::Rect),
    ]))
}

/// `mixed` from a newer format, which loads read-only.
fn read_only() -> Document {
    let text = write(mixed().board())
        .unwrap()
        .replacen("version=0", "version=1", 1);
    let d = doc_from_text(&text);
    assert!(d.is_read_only(), "a newer format loads read-only");
    d
}

fn new_text(effect: &Effect) -> &Element {
    let Effect::EditText(TextTarget::New(e)) = effect else {
        panic!("expected a new text, got {effect:?}");
    };
    e
}

#[test]
fn a_click_with_the_text_tool_opens_a_new_text_there() {
    let (mut t, mut d) = (tools(), empty());
    t.set(ToolKind::Text, &d);
    let effect = feed(&mut t, &mut d, left(40.4, 60.6), 1.0);
    let e = new_text(&effect);
    assert_eq!(
        e.kind,
        Kind::Text(Text::new(Point::new(40, 61), String::new()))
    );
    assert_eq!(e.stroke, Stroke::default());
    assert!(
        d.board().get(&e.id).is_none(),
        "nothing lands before the commit"
    );
    assert_eq!(
        t.active(),
        ToolKind::Text,
        "the tool stays while the editor is open"
    );
    assert!(t.is_idle());
    assert_eq!(feed(&mut t, &mut d, up(40.4, 60.6), 1.0), Effect::None);
}

#[test]
fn the_tool_returns_to_select_when_the_session_ends() {
    let (mut t, mut d) = (tools(), empty());
    t.set(ToolKind::Text, &d);
    feed(&mut t, &mut d, left(0.0, 0.0), 1.0);
    assert_eq!(t.text_ended(), Effect::Redraw);
    assert_eq!(t.active(), ToolKind::Select);
    assert_eq!(t.text_ended(), Effect::None);
}

#[test]
fn a_committed_new_text_lands_beside_what_is_there() {
    let mut d = doc(&board_of(vec![rect("a", "a1", 0, 0)]));
    let mut t = tools();
    t.set(ToolKind::Text, &d);
    let Effect::EditText(target) = feed(&mut t, &mut d, left(500.0, 500.0), 1.0) else {
        panic!("a text tool press opens the editor");
    };
    let edit = target.commit("hello").unwrap().unwrap();
    assert!(d.apply(edit, &STUB).unwrap());
    assert_eq!(d.board().len(), 2);
}

#[test]
fn a_text_tool_press_on_a_board_with_no_key_left_is_refused() {
    let mut d = doc(&board_of(vec![rect("h", &"z".repeat(64), 0, 0)]));
    let mut t = tools();
    t.set(ToolKind::Text, &d);
    let effect = feed(&mut t, &mut d, left(0.0, 0.0), 1.0);
    assert!(matches!(effect, Effect::Refused(ref l) if l.limit == Limit::Order));
}

#[test]
fn a_double_click_on_empty_canvas_opens_a_new_text() {
    let mut t = tools();
    let effect = t.double_click(&mixed(), (1000.0, 1000.0), 1.0);
    assert_eq!(
        new_text(&effect).kind,
        Kind::Text(Text::new(Point::new(1000, 1000), String::new()))
    );
}

#[test]
fn a_double_click_on_a_text_box_or_arrow_edits_it() {
    let d = mixed();
    for (at, want) in [
        ((10.0, 10.0), "tx"),
        ((400.0, 50.0), "bx"),
        ((100.0, 300.0), "ar"),
    ] {
        let mut t = tools();
        assert_eq!(
            t.double_click(&d, at, 1.0),
            Effect::EditText(TextTarget::Element(id(want))),
            "{want}"
        );
    }
}

#[test]
fn a_double_click_inside_an_unfilled_box_edits_its_label() {
    let d = mixed();
    for (at, want) in [
        ((700.0, 80.0), "ub"),
        ((1000.0, 50.0), "ue"),
        ((1300.0, 50.0), "ud"),
    ] {
        let mut t = tools();
        assert_eq!(
            t.double_click(&d, at, 1.0),
            Effect::EditText(TextTarget::Element(id(want))),
            "{want}"
        );
    }
}

#[test]
fn a_text_inside_an_unfilled_box_wins_over_the_box() {
    let mut t = tools();
    assert_eq!(
        t.double_click(&mixed(), (625.0, 25.0), 1.0),
        Effect::EditText(TextTarget::Element(id("in")))
    );
}

#[test]
fn the_topmost_of_overlapping_unfilled_boxes_is_edited() {
    let mut t = tools();
    assert_eq!(
        t.double_click(&mixed(), (150.0, 875.0), 1.0),
        Effect::EditText(TextTarget::Element(id("topbox")))
    );
}

#[test]
fn a_corner_outside_an_ellipse_or_diamond_is_canvas() {
    // Inside the bounds, outside the shape.
    for at in [(910.0, 10.0), (1210.0, 10.0)] {
        let mut t = tools();
        let effect = t.double_click(&mixed(), at, 1.0);
        assert_eq!(
            new_text(&effect).kind,
            Kind::Text(Text::new(
                Point::new(at.0 as i32, at.1 as i32),
                String::new()
            )),
            "{at:?}"
        );
    }
}

#[test]
fn a_double_click_on_a_line_does_nothing() {
    let mut t = tools();
    assert_eq!(t.double_click(&mixed(), (100.0, 600.0), 1.0), Effect::None);
}

#[test]
fn a_double_click_on_a_line_across_an_unfilled_box_does_nothing() {
    let line = el(
        "ln",
        "a2",
        Kind::Line(Path::new(
            Point::new(-50, 50),
            vec![Point::new(0, 0), Point::new(3000, 0)],
        )),
    );
    let d = doc(&board_of(vec![rect("ub", "a1", 0, 0), line]));
    let mut t = tools();
    assert_eq!(t.double_click(&d, (100.0, 50.0), 1.0), Effect::None);
}

#[test]
fn a_double_click_mid_gesture_does_nothing() {
    let (mut t, mut d) = (tools(), mixed());
    feed(&mut t, &mut d, left(1000.0, 1000.0), 1.0);
    assert!(!t.is_idle());
    assert_eq!(t.double_click(&d, (1000.0, 1000.0), 1.0), Effect::None);
}

#[test]
fn enter_edits_the_one_selected_text_box_or_arrow() {
    let mut d = mixed();
    let t = tools();
    for i in ["tx", "bx", "ar"] {
        d.select(sel(&[i]));
        assert_eq!(
            t.enter(&d),
            Effect::EditText(TextTarget::Element(id(i))),
            "{i}"
        );
    }
}

#[test]
fn enter_with_none_several_or_a_line_selected_does_nothing() {
    let mut d = mixed();
    let t = tools();
    assert_eq!(t.enter(&d), Effect::None);
    d.select(sel(&["tx", "bx"]));
    assert_eq!(t.enter(&d), Effect::None);
    d.select(sel(&["ln"]));
    assert_eq!(t.enter(&d), Effect::None);
}

#[test]
fn a_read_only_board_opens_no_editor() {
    let mut d = read_only();
    let mut t = tools();
    assert_eq!(t.set(ToolKind::Text, &d), Effect::None);
    assert_eq!(t.active(), ToolKind::Select);
    assert_eq!(t.double_click(&d, (1000.0, 1000.0), 1.0), Effect::None);
    assert_eq!(t.double_click(&d, (10.0, 10.0), 1.0), Effect::None);
    assert_eq!(t.double_click(&d, (700.0, 80.0), 1.0), Effect::None);
    d.select(sel(&["bx"]));
    assert_eq!(t.enter(&d), Effect::None);
}

#[test]
fn a_text_tool_press_on_a_read_only_board_opens_nothing() {
    let (mut t, writable) = (tools(), empty());
    t.set(ToolKind::Text, &writable);
    let mut d = read_only();
    assert_eq!(feed(&mut t, &mut d, left(0.0, 0.0), 1.0), Effect::None);
}
