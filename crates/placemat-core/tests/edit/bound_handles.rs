//! Dragging an arrow end re-binds it, frees it, or binds a free end.

use placemat_core::board::{Anchor, Point};
use placemat_core::edit::{Document, Edit, Effect, Geometry, Handle, LineEnd};

use crate::board_util::ALL_KINDS;
use crate::create::{feed, left, mv, mv_unbound, tools, up};
use crate::resizing::{drag, selected, spot};
use crate::util::{STUB, changed_lines, id, text};

const BOUND: &str = "9rLm2xQe";
const FREE: &str = "aFree001";

/// The lines `d`'s board changed from ALL_KINDS, owned.
fn changed(d: &Document) -> Vec<(String, String)> {
    let after = text(d);
    changed_lines(ALL_KINDS, &after)
        .into_iter()
        .map(|(a, b)| (a.to_owned(), b.to_owned()))
        .collect()
}

fn pair(a: &str, b: &str) -> Vec<(String, String)> {
    vec![(a.to_owned(), b.to_owned())]
}

#[test]
fn a_bound_end_dragged_to_open_canvas_is_freed() {
    let (mut t, mut d) = (tools(), selected(&[BOUND]));
    let effect = drag(&mut t, &mut d, Handle::End, (0.0, 430.0), false);
    let to = Geometry::End {
        end: LineEnd::End,
        to: Point::new(4_800, 6_000),
    };
    assert_eq!(
        effect,
        Effect::Commit(Edit::Resize {
            id: id(BOUND),
            geometry: to
        })
    );
    assert_eq!(
        changed(&d),
        pair("    to \"7hWc4nRd\" x=0 y=0.5", "    to 480 600")
    );
    assert!(d.undo(&STUB));
    assert_eq!(text(&d), ALL_KINDS);
}

#[test]
fn a_bound_end_dragged_onto_another_shape_rebinds() {
    let (mut t, mut d) = (tools(), selected(&[BOUND]));
    // To (580, 318): two units above the ellipse's top point.
    let effect = drag(&mut t, &mut d, Handle::End, (100.0, 148.0), false);
    let bind = Geometry::Bind {
        end: LineEnd::End,
        target: id("b2Dy6sKu"),
        anchor: Anchor::new(5_000, 0),
    };
    assert_eq!(
        effect,
        Effect::Commit(Edit::Resize {
            id: id(BOUND),
            geometry: bind
        })
    );
    assert_eq!(
        changed(&d),
        pair(
            "    to \"7hWc4nRd\" x=0 y=0.5",
            "    to \"b2Dy6sKu\" x=0.5 y=0"
        )
    );
}

#[test]
fn an_end_dragged_onto_the_other_ends_target_stays_free() {
    let (mut t, mut d) = (tools(), selected(&[BOUND]));
    drag(&mut t, &mut d, Handle::Start, (220.0, 0.0), false);
    assert_eq!(
        changed(&d),
        pair("    from \"3kTq8wZp\" x=1 y=0.5", "    from 500 170")
    );
}

#[test]
fn a_free_end_dragged_onto_a_shape_binds() {
    let (mut t, mut d) = (tools(), selected(&[FREE]));
    // From (-40, -7) to (100, 115): five units above the web client's top edge.
    drag(&mut t, &mut d, Handle::End, (140.0, 122.0), false);
    assert_eq!(
        changed(&d),
        pair("    to -40 -7", "    to \"3kTq8wZp\" x=0.1 y=0")
    );
}

#[test]
fn the_hint_follows_the_drag_and_no_bind_on_the_last_move_keeps_it_free() {
    let (mut t, mut d) = (tools(), selected(&[FREE]));
    let (x, y) = spot(&d, &t, Handle::End, 1.0);
    feed(&mut t, &mut d, left(x, y), 1.0);
    feed(&mut t, &mut d, mv(x + 140.0, y + 122.0, false), 1.0);
    assert_eq!(t.bind_hint(), Some(id("3kTq8wZp")));
    feed(&mut t, &mut d, mv_unbound(x + 140.0, y + 122.0), 1.0);
    assert_eq!(t.bind_hint(), None);
    feed(&mut t, &mut d, up(x + 140.0, y + 122.0), 1.0);
    assert_eq!(changed(&d), pair("    to -40 -7", "    to 100 115"));
    assert_eq!(t.bind_hint(), None);
}

#[test]
fn a_bound_end_draft_is_what_commits() {
    let (mut t, mut d) = (tools(), selected(&[BOUND]));
    let (x, y) = spot(&d, &t, Handle::End, 1.0);
    feed(&mut t, &mut d, left(x, y), 1.0);
    feed(&mut t, &mut d, mv(x + 100.0, y + 148.0, false), 1.0);
    let draft = t.resizing().cloned().expect("a draft");
    feed(&mut t, &mut d, up(x + 100.0, y + 148.0), 1.0);
    assert_eq!(d.board().get(&id(BOUND)), Some(&draft));
}
