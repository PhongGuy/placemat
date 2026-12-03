//! The editor's target and what its commit becomes.

use placemat_core::board::{Kind, Limit, Point, Text, load, write};
use placemat_core::edit::{Edit, EditError, TextTarget};

use crate::create::empty;
use crate::util::{STUB, el, id, sel, text};

/// A new text draft "n" at `at`, as the tools hand it over.
fn draft(at: (i32, i32)) -> TextTarget {
    let e = el(
        "n",
        "a1",
        Kind::Text(Text::new(Point::new(at.0, at.1), String::new())),
    );
    TextTarget::New(Box::new(e))
}

#[test]
fn a_new_text_commits_as_one_insert_with_lf_line_ends() {
    let mut d = empty();
    let before = text(&d);
    let edit = draft((40, 61)).commit("日本\r\nx").unwrap().unwrap();
    let Edit::Insert { elements } = &edit else {
        panic!("expected an insert, got {edit:?}");
    };
    assert_eq!(elements.len(), 1);
    assert!(d.apply(edit, &STUB).unwrap());
    assert_eq!(d.history_len(), 1);
    assert_eq!(d.selection(), &sel(&["n"]));
    let saved = text(&d);
    assert!(saved.contains("    at 40 61\n"), "{saved}");
    assert!(
        saved.contains("    content \"日本\\nx\"\n    font family=hand size=20 align=left\n"),
        "{saved}"
    );
    assert!(d.undo(&STUB));
    assert_eq!(text(&d), before);
}

#[test]
fn a_new_hidden_and_right_to_left_text_round_trips() {
    let typed = "مرحبا\u{200f} report\u{202e}txt.exe";
    let mut d = empty();
    let edit = draft((0, 0)).commit(typed).unwrap().unwrap();
    assert!(d.apply(edit, &STUB).unwrap());
    let saved = text(&d);
    assert!(
        saved.contains(r#"    content "مرحبا\u{200f} report\u{202e}txt.exe""#),
        "{saved}"
    );
    let again = load(saved.as_bytes()).unwrap();
    assert_eq!(
        write(&again.board).unwrap(),
        saved,
        "the bytes do not round-trip"
    );
    let Kind::Text(t) = &again.board.get(&id("n")).unwrap().kind else {
        panic!("not a text");
    };
    assert_eq!(t.content, typed);
}

#[test]
fn an_empty_new_text_inserts_nothing() {
    assert_eq!(draft((0, 0)).commit("").unwrap(), None);
}

#[test]
fn a_whitespace_only_new_text_inserts_nothing() {
    for typed in [" \t\n", "\u{a0}", "\r\n"] {
        assert_eq!(draft((0, 0)).commit(typed).unwrap(), None, "{typed:?}");
    }
}

#[test]
fn a_new_text_of_only_a_hidden_character_is_inserted() {
    let edit = draft((0, 0)).commit("\u{200b}").unwrap();
    assert!(matches!(edit, Some(Edit::Insert { .. })), "{edit:?}");
}

#[test]
fn a_new_text_keeps_spaces_around_its_content() {
    let mut d = empty();
    let edit = draft((0, 0)).commit("  hi \t").unwrap().unwrap();
    assert!(d.apply(edit, &STUB).unwrap());
    let Kind::Text(t) = &d.board().get(&id("n")).unwrap().kind else {
        panic!("not a text");
    };
    assert_eq!(t.content, "  hi \t");
}

#[test]
fn a_new_text_past_the_caps_is_refused() {
    for typed in ["x\n".repeat(16), "é".repeat(257), "x\r".repeat(16)] {
        match draft((0, 0)).commit(&typed) {
            Err(EditError::Limit(l)) => assert_eq!(l.limit, Limit::Range),
            other => panic!("{typed:?}: expected a range refusal, got {other:?}"),
        }
    }
}

#[test]
fn an_element_target_commits_set_text_as_typed() {
    let edit = TextTarget::Element(id("a")).commit("hi\r\n").unwrap();
    assert_eq!(
        edit,
        Some(Edit::SetText {
            id: id("a"),
            text: "hi\r\n".to_owned(),
        })
    );
}
