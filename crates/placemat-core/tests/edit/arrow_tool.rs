//! The arrow tool binds the ends it starts and finishes on, unless no-bind is held.

use placemat_core::board::{Arrow, Kind};
use placemat_core::edit::{Document, Effect, Pointer, ToolKind, Tools};

use crate::board_util::ALL_KINDS;
use crate::create::{apply, feed, left, left_unbound, mv, mv_unbound, tools, up};
use crate::util::{board_of, bound, doc, doc_from_text, free, id, rect, text};

/// a over 0..200 and b over 400..600, both 0..100 high.
fn two() -> Document {
    doc(&board_of(vec![
        rect("a", "a1", 0, 0),
        rect("b", "a2", 400, 0),
    ]))
}

fn arrow_tool(t: &mut Tools, d: &mut Document) {
    let picked = t.set(ToolKind::Arrow, d);
    apply(d, &picked);
}

fn hover(x: f64, y: f64) -> Pointer {
    Pointer::Move {
        at: (x, y),
        held: false,
        shift: false,
        no_bind: false,
    }
}

/// The one arrow on the board.
fn drawn(d: &Document) -> Arrow {
    let arrows: Vec<Arrow> = d
        .board()
        .elements()
        .filter_map(|e| {
            if let Kind::Arrow(a) = &e.kind {
                Some(a.clone())
            } else {
                None
            }
        })
        .collect();
    assert_eq!(arrows.len(), 1, "one arrow drawn");
    arrows[0].clone()
}

/// Draws with the arrow tool from `press` through `moves`, releasing at the last move.
fn draw(press: Pointer, moves: &[Pointer], at: (f64, f64)) -> Document {
    let (mut t, mut d) = (tools(), two());
    arrow_tool(&mut t, &mut d);
    feed(&mut t, &mut d, press, 1.0);
    for m in moves {
        feed(&mut t, &mut d, *m, 1.0);
    }
    let released = feed(&mut t, &mut d, up(at.0, at.1), 1.0);
    assert!(matches!(released, Effect::Commit(_)), "{released:?}");
    d
}

#[test]
fn an_arrow_from_one_shape_to_another_binds_both_ends() {
    let d = draw(left(205.0, 50.0), &[mv(395.0, 50.0, false)], (395.0, 50.0));
    let a = drawn(&d);
    assert_eq!(
        (a.from, a.to),
        (bound("a", 10_000, 5_000), bound("b", 0, 5_000))
    );
    let saved = text(&d);
    assert!(saved.contains("    from \"a\" x=1 y=0.5\n"), "{saved}");
    assert!(saved.contains("    to \"b\" x=0 y=0.5\n"), "{saved}");
    assert_eq!(d.history_len(), 1);
}

#[test]
fn no_bind_keeps_an_end_free() {
    let d = draw(
        left_unbound(205.0, 50.0),
        &[mv_unbound(395.0, 50.0)],
        (395.0, 50.0),
    );
    let a = drawn(&d);
    assert_eq!((a.from, a.to), (free(205, 50), free(395, 50)));
    // The release keeps the last move's no-bind, whatever the press held.
    let d = draw(left(205.0, 50.0), &[mv_unbound(395.0, 50.0)], (395.0, 50.0));
    let a = drawn(&d);
    assert_eq!((a.from, a.to), (bound("a", 10_000, 5_000), free(395, 50)));
    let moves = [mv_unbound(300.0, 50.0), mv(395.0, 50.0, false)];
    let d = draw(left_unbound(205.0, 50.0), &moves, (395.0, 50.0));
    let a = drawn(&d);
    assert_eq!((a.from, a.to), (free(205, 50), bound("b", 0, 5_000)));
}

#[test]
fn an_end_over_the_start_shape_stays_free() {
    let d = draw(left(20.0, 50.0), &[mv(180.0, 50.0, false)], (180.0, 50.0));
    let a = drawn(&d);
    assert_eq!((a.from, a.to), (bound("a", 0, 5_000), free(180, 50)));
}

#[test]
fn the_hint_follows_the_end_and_clears_on_commit() {
    let (mut t, mut d) = (tools(), two());
    arrow_tool(&mut t, &mut d);
    assert_eq!(t.bind_hint(), None);
    feed(&mut t, &mut d, left(205.0, 50.0), 1.0);
    assert_eq!(t.bind_hint(), Some(id("a")));
    feed(&mut t, &mut d, mv(300.0, 50.0, false), 1.0);
    assert_eq!(t.bind_hint(), None, "open canvas");
    feed(&mut t, &mut d, mv(395.0, 50.0, false), 1.0);
    assert_eq!(t.bind_hint(), Some(id("b")));
    feed(&mut t, &mut d, mv_unbound(395.0, 50.0), 1.0);
    assert_eq!(t.bind_hint(), None, "no-bind hides it");
    feed(&mut t, &mut d, mv(395.0, 50.0, false), 1.0);
    feed(&mut t, &mut d, up(395.0, 50.0), 1.0);
    assert_eq!(t.bind_hint(), None, "the commit clears it");
}

#[test]
fn a_hover_repaints_only_when_the_hint_changes() {
    let (mut t, mut d) = (tools(), two());
    arrow_tool(&mut t, &mut d);
    assert_eq!(
        feed(&mut t, &mut d, hover(205.0, 50.0), 1.0),
        Effect::Redraw
    );
    assert_eq!(t.bind_hint(), Some(id("a")));
    assert_eq!(feed(&mut t, &mut d, hover(206.0, 50.0), 1.0), Effect::None);
    assert_eq!(
        feed(&mut t, &mut d, hover(300.0, 300.0), 1.0),
        Effect::Redraw
    );
    assert_eq!(t.bind_hint(), None);
    feed(&mut t, &mut d, hover(205.0, 50.0), 1.0);
    assert_eq!(t.escape(&d), Effect::Redraw, "escape returns to Select");
    assert_eq!(t.bind_hint(), None);
    assert_eq!(feed(&mut t, &mut d, hover(205.0, 50.0), 1.0), Effect::None);
    assert_eq!(
        t.bind_hint(),
        None,
        "the select tool hints nothing on hover"
    );
}

#[test]
fn a_read_only_board_starts_no_binding() {
    // `set` refuses a creation tool on a read-only board, so the tool is picked on a writable
    // one and then fed a read-only one: only the tool's own read-only guard can stop it.
    let newer = ALL_KINDS.replacen("version=0", "version=1", 1);
    let (writable, mut ro) = (doc_from_text(ALL_KINDS), doc_from_text(&newer));
    let before = ro.board().clone();
    let mut t = tools();
    t.set(ToolKind::Arrow, &writable);
    assert_eq!(t.active(), ToolKind::Arrow);
    // (285, 170) is five units right of the web client, which a writable board binds.
    let mut w = doc_from_text(ALL_KINDS);
    assert_eq!(
        feed(&mut t, &mut w, hover(285.0, 170.0), 1.0),
        Effect::Redraw
    );
    assert!(t.bind_hint().is_some());
    t.abandon(&w);
    assert_eq!(t.bind_hint(), None);
    assert_eq!(
        feed(&mut t, &mut ro, hover(285.0, 170.0), 1.0),
        Effect::None
    );
    assert_eq!(t.bind_hint(), None);
    feed(&mut t, &mut ro, left(285.0, 170.0), 1.0);
    feed(&mut t, &mut ro, mv(470.0, 170.0, false), 1.0);
    assert_eq!(t.bind_hint(), None);
    assert!(t.draft().is_none());
    feed(&mut t, &mut ro, up(470.0, 170.0), 1.0);
    // The writer refuses a newer version, so the board is compared rather than its text.
    assert_eq!(ro.board(), &before);
    assert_eq!(ro.history_len(), 0);
}
