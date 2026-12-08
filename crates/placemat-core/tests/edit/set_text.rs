//! Edit::SetText on content and labels: saved bytes, one undo step, caps, line endings.

use placemat_core::board::{Kind, Limit, Path, Point, Text, load, write};
use placemat_core::edit::{Edit, EditError, editable_text};

use crate::board_util::newer_board;
use crate::style::{WEB, canonical};
use crate::util::{STUB, arrow, doc_from_text, el, filled, free, id, in_block, rect, text};

/// The canonical text board's first text, whose content is two lines.
pub const NOTE: &str = "q1Nf3jTb";
/// Its content line as written.
pub const NOTE_CONTENT: &str = r#"content "Sketch of the v1 request path.\nNot to scale.""#;
/// The canonical arrow board's labelled arrow.
pub const LINK: &str = "9rLm2xQe";
/// The canonical arrow board's free, unlabelled arrow.
pub const LOOSE: &str = "aFree001";

pub fn set(i: &str, t: &str) -> Edit {
    Edit::SetText {
        id: id(i),
        text: t.to_owned(),
    }
}

/// `board` after one SetText of `t` on `i`, which must land as exactly one undo step.
pub fn committed(board: &str, i: &str, t: &str) -> String {
    let mut d = doc_from_text(board);
    assert!(
        d.apply(set(i, t), &STUB).unwrap(),
        "{i}: {t:?} changed nothing"
    );
    assert_eq!(d.history_len(), 1, "one session is one undo step");
    text(&d)
}

/// SetText of `t` on `i` changes nothing, records nothing and leaves the bytes alone.
pub fn unchanged(board: &str, i: &str, t: &str) {
    let mut d = doc_from_text(board);
    assert!(
        !d.apply(set(i, t), &STUB).unwrap(),
        "{i}: {t:?} changed the board"
    );
    assert_eq!(d.history_len(), 0, "{i}: a no-op was recorded");
    assert!(!d.is_dirty(), "{i}: a no-op dirtied the board");
    assert_eq!(text(&d), board, "{i}: the bytes moved");
}

/// SetText of `t` on `i` is refused as out of range and leaves the board as it was.
fn refused(board: &str, i: &str, t: &str) {
    let mut d = doc_from_text(board);
    match d.apply(set(i, t), &STUB) {
        Err(EditError::Limit(l)) => assert_eq!(l.limit, Limit::Range, "{i}"),
        other => panic!("{i}: expected a range refusal, got {other:?}"),
    }
    assert_eq!(d.history_len(), 0, "{i}: a refusal was recorded");
    assert_eq!(text(&d), board, "{i}: a refusal moved the bytes");
}

/// Committing `t` on `i` rewrites `from` to `to` in its block and nothing else, and the
/// result loads and writes back byte for byte.
fn golden(board: &str, i: &str, t: &str, from: &str, to: &str) -> String {
    let got = committed(board, i, t);
    assert_eq!(got, in_block(board, i, from, to), "{i}: {t:?}");
    let again = load(got.as_bytes()).unwrap();
    assert_eq!(
        write(&again.board).unwrap(),
        got,
        "{i}: the bytes do not round-trip"
    );
    got
}

/// The label of box or arrow `i` on `board`, as loaded.
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "every other kind, present or future, has no label"
)]
fn label_of(board: &str, i: &str) -> Option<String> {
    let d = doc_from_text(board);
    match &d.board().get(&id(i)).unwrap().kind {
        Kind::Rect(b) | Kind::Ellipse(b) | Kind::Diamond(b) => b.label.clone(),
        Kind::Arrow(a) => a.label.clone(),
        other => panic!("no label on {other:?}"),
    }
}

#[test]
fn the_editor_opens_with_the_content_or_the_label() {
    let note = el(
        "t",
        "a1",
        Kind::Text(Text::new(Point::new(0, 0), "日本".to_owned())),
    );
    assert_eq!(editable_text(&note), Some("日本"));
    let mut labelled = filled("b", "a2", 0, 0);
    if let Kind::Rect(b) = &mut labelled.kind {
        b.label = Some("Web".to_owned());
    }
    assert_eq!(editable_text(&labelled), Some("Web"));
    assert_eq!(editable_text(&rect("r", "a3", 0, 0)), Some(""));
    assert_eq!(
        editable_text(&arrow("a", "a4", free(0, 0), free(9, 9))),
        Some("")
    );
    let line = el(
        "l",
        "a5",
        Kind::Line(Path::new(Point::new(0, 0), vec![Point::new(0, 0); 2])),
    );
    assert_eq!(editable_text(&line), None);
}

#[test]
fn cjk_content_replaces_the_content_line() {
    golden(
        &canonical("text"),
        NOTE,
        "日本語のメモ\n二行目",
        NOTE_CONTENT,
        r#"content "日本語のメモ\n二行目""#,
    );
}

#[test]
fn right_to_left_text_replaces_the_label_line() {
    golden(
        &canonical("rect"),
        WEB,
        "مرحبا بالعالم",
        r#"label "Web client""#,
        r#"label "مرحبا بالعالم""#,
    );
}

#[test]
fn hidden_characters_are_kept_and_escaped() {
    let typed = "report\u{202e}txt.exe\u{200b}";
    let got = golden(
        &canonical("rect"),
        WEB,
        typed,
        r#"label "Web client""#,
        r#"label "report\u{202e}txt.exe\u{200b}""#,
    );
    assert_eq!(label_of(&got, WEB).as_deref(), Some(typed));
}

#[test]
fn hidden_and_right_to_left_content_round_trips() {
    let typed = "مرحبا\u{200f} report\u{202e}txt.exe";
    let got = golden(
        &canonical("text"),
        NOTE,
        typed,
        NOTE_CONTENT,
        r#"content "مرحبا\u{200f} report\u{202e}txt.exe""#,
    );
    let d = doc_from_text(&got);
    let Kind::Text(t) = &d.board().get(&id(NOTE)).unwrap().kind else {
        panic!("not a text");
    };
    assert_eq!(t.content, typed);
}

#[test]
fn an_unlabelled_arrow_gains_a_label_line() {
    golden(
        &canonical("arrow"),
        LOOSE,
        "→ 次へ",
        "\n    z \"a4\"",
        "\n    label \"→ 次へ\"\n    z \"a4\"",
    );
}

#[test]
fn crlf_and_lone_cr_commit_as_lf() {
    golden(
        &canonical("text"),
        "q2Code00",
        "one\r\ntwo\rthree",
        r#"content "fn main() {}""#,
        r#"content "one\ntwo\nthree""#,
    );
}

#[test]
fn undo_restores_the_bytes_and_redo_reapplies() {
    let board = canonical("arrow");
    let mut d = doc_from_text(&board);
    assert!(d.apply(set(LINK, "gRPC"), &STUB).unwrap());
    let after = text(&d);
    assert!(d.undo(&STUB));
    assert_eq!(text(&d), board);
    assert!(!d.is_dirty());
    assert!(d.redo(&STUB));
    assert_eq!(text(&d), after);
}

#[test]
fn unchanged_text_records_nothing() {
    let note = "Sketch of the v1 request path.\nNot to scale.";
    unchanged(&canonical("text"), NOTE, note);
    unchanged(&canonical("text"), NOTE, &note.replace('\n', "\r\n"));
    unchanged(&canonical("rect"), WEB, "Web client");
}

#[test]
fn a_lone_cr_from_disk_is_unchanged_and_kept() {
    let board = in_block(
        &canonical("rect"),
        WEB,
        r#"label "Web client""#,
        r#"label "Web\rclient""#,
    );
    unchanged(&board, WEB, "Web\nclient");
    unchanged(&board, WEB, "Web\rclient");
}

#[test]
fn the_caps_refuse_the_commit() {
    let board = canonical("rect");
    refused(&board, WEB, &"x\n".repeat(16));
    refused(&board, WEB, &"é".repeat(257));
    // Counted after normalisation: sixteen lone CRs make seventeen lines.
    refused(&board, WEB, &"x\r".repeat(16));
}

#[test]
fn text_at_the_caps_commits() {
    let full = vec!["日".repeat(256); 16].join("\n");
    let got = committed(&canonical("rect"), WEB, &full);
    assert_eq!(label_of(&got, WEB), Some(full));
}

#[test]
fn a_loaded_label_past_the_caps_commits_back_unchanged() {
    let long = "x".repeat(300);
    let board = in_block(
        &canonical("rect"),
        WEB,
        r#"label "Web client""#,
        &format!("label \"{long}\""),
    );
    unchanged(&board, WEB, &long);
}

#[test]
fn a_read_only_board_refuses_set_text() {
    let board = newer_board(&canonical("rect"));
    let mut d = doc_from_text(&board);
    assert!(d.is_read_only());
    assert!(matches!(
        d.apply(set(WEB, "x"), &STUB),
        Err(EditError::ReadOnly)
    ));
}

#[test]
fn a_line_or_a_missing_id_changes_nothing() {
    unchanged(&canonical("line"), "e5Gp0vXa", "x");
    unchanged(&canonical("freedraw"), "f7Hj2kLm", "x");
    unchanged(&canonical("rect"), "nope", "x");
}
