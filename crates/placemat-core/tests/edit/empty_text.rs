//! Empty text on commit: a free text is deleted, a label line removed, nothing else recorded.

use placemat_core::board::{ArrowEnd, Kind, Point, Text};
use placemat_core::edit::editable_text;

use crate::set_text::{LINK, LOOSE, NOTE, NOTE_CONTENT, committed, set, unchanged};
use crate::style::{WEB, canonical};
use crate::util::{
    STUB, arrow, board_of, bound, doc, doc_from_text, el, free, id, in_block, sel, text,
};

#[test]
fn empty_text_deletes_a_free_text_in_one_step() {
    let board = canonical("text");
    let mut d = doc_from_text(&board);
    d.select(sel(&[NOTE]));
    assert!(d.apply(set(NOTE, ""), &STUB).unwrap());
    assert!(d.board().get(&id(NOTE)).is_none());
    assert!(
        d.selection().is_empty(),
        "the deleted text leaves the selection"
    );
    assert_eq!(d.history_len(), 1);
    assert!(d.undo(&STUB));
    assert_eq!(text(&d), board);
    assert_eq!(d.selection(), &sel(&[NOTE]));
}

#[test]
fn deleting_a_text_frees_an_arrow_bound_to_it() {
    let note = el(
        "t",
        "a1",
        Kind::Text(Text::new(Point::new(0, 0), "note".to_owned())),
    );
    let link = arrow("ar", "a2", bound("t", 10_000, 5_000), free(300, 0));
    let mut d = doc(&board_of(vec![note, link]));
    let before = text(&d);
    assert!(d.apply(set("t", ""), &STUB).unwrap());
    assert!(d.board().get(&id("t")).is_none());
    let Kind::Arrow(a) = &d.board().get(&id("ar")).unwrap().kind else {
        panic!("not an arrow");
    };
    assert!(matches!(a.from, ArrowEnd::Free(_)), "{:?}", a.from);
    assert_eq!(
        d.history_len(),
        1,
        "the delete and the freed end are one step"
    );
    assert!(d.undo(&STUB));
    assert_eq!(text(&d), before);
}

#[test]
fn empty_text_removes_a_label_line() {
    let rect = canonical("rect");
    assert_eq!(
        committed(&rect, WEB, ""),
        in_block(&rect, WEB, "\n    label \"Web client\"", "")
    );
    let arrows = canonical("arrow");
    assert_eq!(
        committed(&arrows, LINK, ""),
        in_block(&arrows, LINK, "\n    label \"HTTPS\"", "")
    );
}

#[test]
fn an_empty_label_line_is_removed_once() {
    let board = in_block(
        &canonical("rect"),
        WEB,
        r#"label "Web client""#,
        r#"label """#,
    );
    let got = committed(&board, WEB, "");
    assert_eq!(got, in_block(&board, WEB, "\n    label \"\"", ""));
    unchanged(&got, WEB, "");
}

#[test]
fn a_whitespace_label_on_disk_is_removed_once() {
    let board = in_block(
        &canonical("rect"),
        WEB,
        r#"label "Web client""#,
        r#"label " ""#,
    );
    for typed in [" ", ""] {
        let got = committed(&board, WEB, typed);
        assert_eq!(got, in_block(&board, WEB, "\n    label \" \"", ""));
        unchanged(&got, WEB, typed);
    }
}

#[test]
fn empty_text_on_an_unlabelled_box_or_arrow_records_nothing() {
    unchanged(&canonical("rect"), "7hWc4nRd", "");
    unchanged(&canonical("arrow"), LOOSE, "");
}

#[test]
fn whitespace_only_text_deletes_a_text_and_frees_its_arrow() {
    let note = el(
        "t",
        "a1",
        Kind::Text(Text::new(Point::new(0, 0), "note".to_owned())),
    );
    let link = arrow("ar", "a2", bound("t", 10_000, 5_000), free(300, 0));
    let mut d = doc(&board_of(vec![note, link]));
    let before = text(&d);
    assert!(d.apply(set("t", " \t\n"), &STUB).unwrap());
    assert!(d.board().get(&id("t")).is_none());
    let Kind::Arrow(a) = &d.board().get(&id("ar")).unwrap().kind else {
        panic!("not an arrow");
    };
    assert!(matches!(a.from, ArrowEnd::Free(_)), "{:?}", a.from);
    assert_eq!(d.history_len(), 1);
    assert!(d.undo(&STUB));
    assert_eq!(text(&d), before);
}

#[test]
fn whitespace_only_text_removes_a_label_line() {
    let rect = canonical("rect");
    assert_eq!(
        committed(&rect, WEB, " \t\n"),
        in_block(&rect, WEB, "\n    label \"Web client\"", "")
    );
}

#[test]
fn spaces_around_real_content_are_kept() {
    let rect = canonical("rect");
    assert_eq!(
        committed(&rect, WEB, "  Web  "),
        in_block(&rect, WEB, r#"label "Web client""#, r#"label "  Web  ""#)
    );
    let board = canonical("text");
    assert_eq!(
        committed(&board, NOTE, "  Web  "),
        in_block(&board, NOTE, NOTE_CONTENT, r#"content "  Web  ""#)
    );
}

#[test]
fn hidden_characters_alone_are_kept() {
    let mut d = doc_from_text(&canonical("text"));
    assert!(d.apply(set(NOTE, "\u{200B}"), &STUB).unwrap());
    let kept = d.board().get(&id(NOTE)).and_then(editable_text);
    assert_eq!(kept, Some("\u{200B}"));
}

#[test]
fn a_unicode_blank_deletes_a_free_text() {
    let mut d = doc_from_text(&canonical("text"));
    assert!(d.apply(set(NOTE, "\u{A0}"), &STUB).unwrap());
    assert!(d.board().get(&id(NOTE)).is_none());
}
