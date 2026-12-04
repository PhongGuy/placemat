//! Edit::Style on strokes and heads: a pick rewrites one line per element, as one undo step.

use placemat_core::board::{Colour, Dash, Head};
use placemat_core::edit::{Edit, StylePatch};

use crate::board_util::fixture;
use crate::util::{STUB, changed_lines, doc_from_text, id, in_block, sel, text};

pub const RED: Colour = Colour::rgb(0xe0, 0x31, 0x31);
/// The first rect of the canonical rect and arrow boards, and of `ALL_KINDS`.
pub const WEB: &str = "3kTq8wZp";
/// Its stroke line, which the arrows and the first text of the canonical boards share.
pub const WEB_STROKE: &str = r##"stroke "#1e1e1e" width=2 roughness=1 dash=solid"##;

/// The canonical fixture `name`, as text.
pub fn canonical(name: &str) -> String {
    fixture(&format!("canonical/{name}.board"))
}

/// A patch with only the fields `set` sets; `StylePatch` is non-exhaustive, so tests build it
/// from the default.
pub fn patch(set: impl FnOnce(&mut StylePatch)) -> StylePatch {
    let mut p = StylePatch::default();
    set(&mut p);
    p
}

pub fn style(ids: &[&str], patch: StylePatch) -> Edit {
    Edit::Style {
        ids: ids.iter().map(|i| id(i)).collect(),
        patch,
    }
}

/// `board` after one restyle of `ids`, which must land as exactly one undo step.
pub fn styled(board: &str, ids: &[&str], p: StylePatch) -> String {
    let mut d = doc_from_text(board);
    let changed = d.apply(style(ids, p), &STUB).unwrap();
    assert!(changed, "the restyle changed nothing");
    assert_eq!(d.history_len(), 1, "one restyle is one undo step");
    text(&d)
}

/// Restyling `id` on `board` rewrites `from` to `to` inside its block and no other line.
pub fn golden(board: &str, id: &str, p: StylePatch, from: &str, to: &str) {
    let got = styled(board, &[id], p);
    assert_eq!(got, in_block(board, id, from, to), "{id}: {from} -> {to}");
    let lines = changed_lines(board, &got);
    assert_eq!(lines.len(), 1, "{id}: {lines:?}");
    assert!(
        !lines[0].0.trim_start().starts_with("seed"),
        "{id}: the seed line changed"
    );
}

/// Restyling `ids` on `board` changes nothing and records nothing.
pub fn unchanged(board: &str, ids: &[&str], p: StylePatch) {
    let mut d = doc_from_text(board);
    let changed = d.apply(style(ids, p), &STUB).unwrap();
    assert!(!changed, "{ids:?}: {p:?} changed the board");
    assert_eq!(d.history_len(), 0, "{ids:?}: a no-op was recorded");
    assert!(!d.is_dirty(), "{ids:?}: a no-op dirtied the board");
    assert_eq!(text(&d), board, "{ids:?}: the bytes moved");
}

#[test]
fn each_stroke_field_rewrites_only_the_stroke_line() {
    let rect = canonical("rect");
    let cases = [
        (
            patch(|p| p.stroke_colour = Some(RED)),
            r##"stroke "#e03131" width=2 roughness=1 dash=solid"##,
        ),
        (
            patch(|p| p.width = Some(40)),
            r##"stroke "#1e1e1e" width=4 roughness=1 dash=solid"##,
        ),
        (
            patch(|p| p.roughness = Some(20)),
            r##"stroke "#1e1e1e" width=2 roughness=2 dash=solid"##,
        ),
        (
            patch(|p| p.dash = Some(Dash::Dotted)),
            r##"stroke "#1e1e1e" width=2 roughness=1 dash=dotted"##,
        ),
    ];
    for (p, to) in cases {
        golden(&rect, WEB, p, WEB_STROKE, to);
    }
}

#[test]
fn an_arrow_takes_the_stroke_and_its_heads() {
    let arrow = canonical("arrow");
    let red = r##"stroke "#e03131" width=2 roughness=1 dash=solid"##;
    golden(
        &arrow,
        "aFree001",
        patch(|p| p.stroke_colour = Some(RED)),
        WEB_STROKE,
        red,
    );
    let (bar, dot) = ("head start=bar end=triangle", "head start=dot end=triangle");
    golden(
        &arrow,
        "aFree001",
        patch(|p| p.start_head = Some(Head::Dot)),
        bar,
        dot,
    );
    // A bound arrow restyles like a free one.
    let (to, bar) = ("head start=none end=arrow", "head start=none end=bar");
    golden(
        &arrow,
        "9rLm2xQe",
        patch(|p| p.end_head = Some(Head::Bar)),
        to,
        bar,
    );
    let heads = canonical("heads");
    let both = patch(|p| {
        p.start_head = Some(Head::Triangle);
        p.end_head = Some(Head::None);
    });
    golden(
        &heads,
        "dot1",
        both,
        "head start=dot end=dot",
        "head start=triangle end=none",
    );
    let (wide, thin) = (
        r##"stroke "#1e1e1e" width=4 roughness=1 dash=solid"##,
        r##"stroke "#1e1e1e" width=1 roughness=1 dash=solid"##,
    );
    golden(&heads, "tri4", patch(|p| p.width = Some(10)), wide, thin);
}

#[test]
fn lines_freehand_and_diamonds_take_the_stroke() {
    golden(
        &canonical("line"),
        "e5Gp0vXa",
        patch(|p| p.roughness = Some(0)),
        r##"stroke "#868e96" width=1 roughness=1 dash=dashed"##,
        r##"stroke "#868e96" width=1 roughness=0 dash=dashed"##,
    );
    golden(
        &canonical("freedraw"),
        "f7Hj2kLm",
        patch(|p| p.width = Some(40)),
        WEB_STROKE,
        r##"stroke "#1e1e1e" width=4 roughness=1 dash=solid"##,
    );
    // Only the stroke line changes, so the fill's explicit alpha `ff` is kept.
    golden(
        &canonical("diamond"),
        "d1Mn5pQr",
        patch(|p| p.width = Some(10)),
        r##"stroke "#868e96" width=0.5 roughness=10 dash=dotted"##,
        r##"stroke "#868e96" width=1 roughness=10 dash=dotted"##,
    );
}

#[test]
fn a_freehand_takes_no_roughness_or_dash() {
    unchanged(
        &canonical("freedraw"),
        &["f7Hj2kLm"],
        patch(|p| {
            p.roughness = Some(0);
            p.dash = Some(Dash::Dashed);
        }),
    );
    let red = r##"stroke "#e03131" width=2 roughness=1 dash=solid"##;
    let every = patch(|p| {
        p.stroke_colour = Some(RED);
        p.roughness = Some(0);
        p.dash = Some(Dash::Dotted);
    });
    golden(&canonical("freedraw"), "f7Hj2kLm", every, WEB_STROKE, red);
}

#[test]
fn a_text_takes_the_stroke_colour_only() {
    let every = patch(|p| {
        p.stroke_colour = Some(RED);
        p.width = Some(40);
        p.roughness = Some(0);
        p.dash = Some(Dash::Dotted);
        p.start_head = Some(Head::Dot);
    });
    let red = r##"stroke "#e03131" width=2 roughness=1 dash=solid"##;
    golden(&canonical("text"), "q1Nf3jTb", every, WEB_STROKE, red);
}

#[test]
fn a_field_the_kind_does_not_take_records_nothing() {
    unchanged(
        &canonical("line"),
        &["e5Gp0vXa"],
        patch(|p| p.start_head = Some(Head::Dot)),
    );
    unchanged(
        &canonical("rect"),
        &[WEB],
        patch(|p| p.end_head = Some(Head::Bar)),
    );
    unchanged(
        &canonical("text"),
        &["q1Nf3jTb"],
        patch(|p| p.width = Some(40)),
    );
}

#[test]
fn a_multi_selection_is_one_undo_step_and_undo_restores_the_bytes() {
    let rect = canonical("rect");
    let both = [WEB, "7hWc4nRd"];
    let mut d = doc_from_text(&rect);
    d.select(sel(&both));
    let dotted = patch(|p| p.dash = Some(Dash::Dotted));
    assert!(d.apply(style(&both, dotted), &STUB).unwrap());
    let after = text(&d);
    let first = r##"stroke "#1e1e1e" width=2 roughness=1 dash=dotted"##;
    let want = in_block(&rect, WEB, WEB_STROKE, first);
    let want = in_block(&want, "7hWc4nRd", "dash=dashed", "dash=dotted");
    assert_eq!(after, want);
    assert_eq!(changed_lines(&rect, &after).len(), 2);
    assert_eq!(d.history_len(), 1);
    assert!(d.is_dirty());
    assert_eq!(d.selection(), &sel(&both));
    assert!(d.undo(&STUB));
    assert_eq!(text(&d), rect);
    assert!(!d.is_dirty());
    assert_eq!(d.selection(), &sel(&both));
    assert!(d.redo(&STUB));
    assert_eq!(text(&d), after);
}
