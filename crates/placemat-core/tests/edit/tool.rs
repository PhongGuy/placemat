//! Pointer gestures through the select tool: click, shift, drag, marquee, pan and cancels.

use placemat_core::edit::{Button, Document, Edit, Effect, Pointer, SelectTool};
use placemat_core::scene::Rect;

use placemat_core::board::write;
use placemat_core::board::{Colour, Fill, FillStyle, Kind};

use crate::board_util::newer_board;
use crate::util::{STUB, board_of, doc, doc_from_text, filled, id, rect, sel};

fn down(x: f64, y: f64, shift: bool) -> Pointer {
    Pointer::Down {
        at: (x, y),
        button: Button::Left,
        shift,
        no_bind: false,
    }
}
fn mv(x: f64, y: f64) -> Pointer {
    Pointer::Move {
        at: (x, y),
        held: true,
        shift: false,
        no_bind: false,
    }
}
fn up(x: f64, y: f64) -> Pointer {
    Pointer::Up {
        at: (x, y),
        button: Button::Left,
    }
}

/// Feeds one event and applies a Select effect, as the app does.
fn feed(t: &mut SelectTool, d: &mut Document, ev: Pointer, zoom: f64) -> Effect {
    let effect = t.pointer(d, ev, zoom, &STUB);
    if let Effect::Select(s) = &effect {
        d.select(s.clone());
    }
    effect
}

fn two_filled() -> Document {
    doc(&board_of(vec![
        filled("a", "a1", 0, 0),
        filled("b", "a2", 300, 0),
    ]))
}

#[test]
fn a_click_selects_the_shape_under_the_pointer() {
    let (mut d, mut t) = (two_filled(), SelectTool::default());
    assert_eq!(
        feed(&mut t, &mut d, down(100.0, 50.0, false), 1.0),
        Effect::Select(sel(&["a"]))
    );
    assert!(!t.is_idle());
    assert_eq!(feed(&mut t, &mut d, up(100.0, 50.0), 1.0), Effect::None);
    assert!(t.is_idle());
    assert_eq!(d.selection(), &sel(&["a"]));
}

#[test]
fn shift_click_adds_then_toggles_off() {
    let (mut d, mut t) = (two_filled(), SelectTool::default());
    feed(&mut t, &mut d, down(100.0, 50.0, false), 1.0);
    feed(&mut t, &mut d, up(100.0, 50.0), 1.0);
    assert_eq!(
        feed(&mut t, &mut d, down(400.0, 50.0, true), 1.0),
        Effect::Select(sel(&["a", "b"]))
    );
    feed(&mut t, &mut d, up(400.0, 50.0), 1.0);
    assert_eq!(
        feed(&mut t, &mut d, down(100.0, 50.0, true), 1.0),
        Effect::Select(sel(&["b"]))
    );
    // The rest of a deselecting gesture does nothing, even past the threshold.
    assert_eq!(feed(&mut t, &mut d, mv(150.0, 50.0), 1.0), Effect::None);
    assert_eq!(feed(&mut t, &mut d, up(150.0, 50.0), 1.0), Effect::None);
    assert!(t.is_idle());
}

#[test]
fn a_drag_past_the_threshold_commits_one_translate_from_the_gesture_start() {
    let (mut d, mut t) = (two_filled(), SelectTool::default());
    let zoom = 2.0;
    feed(&mut t, &mut d, down(100.0, 50.0, false), zoom);
    // 0.5 world units at zoom 2 is 1 px: under the 4 px threshold.
    assert_eq!(feed(&mut t, &mut d, mv(100.5, 50.0), zoom), Effect::None);
    assert_eq!(t.preview(), None);
    assert_eq!(feed(&mut t, &mut d, mv(103.3, 51.2), zoom), Effect::Redraw);
    assert_eq!(t.preview(), Some((3, 1)));
    assert_eq!(feed(&mut t, &mut d, mv(110.6, 50.0), zoom), Effect::Redraw);
    assert_eq!(t.preview(), Some((11, 0)));
    let commit = Effect::Commit(Edit::Translate {
        ids: vec![id("a")],
        dx: 11,
        dy: 0,
    });
    assert_eq!(feed(&mut t, &mut d, up(110.6, 50.0), zoom), commit);
    assert!(t.is_idle());
    assert_eq!(t.preview(), None);
}

#[test]
fn escape_mid_drag_commits_nothing() {
    let (mut d, mut t) = (two_filled(), SelectTool::default());
    feed(&mut t, &mut d, down(100.0, 50.0, false), 1.0);
    feed(&mut t, &mut d, mv(140.0, 50.0), 1.0);
    assert_eq!(t.escape(&d), Effect::Redraw);
    assert!(t.is_idle());
    assert_eq!(t.preview(), None);
    assert_eq!(feed(&mut t, &mut d, up(140.0, 50.0), 1.0), Effect::None);
    assert_eq!(d.selection(), &sel(&["a"]));
}

#[test]
fn escape_when_idle_clears_the_selection() {
    let (mut d, mut t) = (two_filled(), SelectTool::default());
    assert_eq!(t.escape(&d), Effect::None);
    d.select(sel(&["a"]));
    assert_eq!(t.escape(&d), Effect::Select(sel(&[])));
}

#[test]
fn a_move_with_no_button_cancels_the_drag() {
    let (mut d, mut t) = (two_filled(), SelectTool::default());
    feed(&mut t, &mut d, down(100.0, 50.0, false), 1.0);
    feed(&mut t, &mut d, mv(140.0, 50.0), 1.0);
    let lost = Pointer::Move {
        at: (150.0, 50.0),
        held: false,
        shift: false,
        no_bind: false,
    };
    assert_eq!(feed(&mut t, &mut d, lost, 1.0), Effect::Redraw);
    assert!(t.is_idle());
    assert_eq!(feed(&mut t, &mut d, up(150.0, 50.0), 1.0), Effect::None);
}

#[test]
fn a_click_on_empty_canvas_clears_unless_shift() {
    let (mut d, mut t) = (two_filled(), SelectTool::default());
    d.select(sel(&["a"]));
    feed(&mut t, &mut d, down(1000.0, 1000.0, true), 1.0);
    assert_eq!(feed(&mut t, &mut d, up(1000.0, 1000.0), 1.0), Effect::None);
    assert_eq!(d.selection(), &sel(&["a"]));
    feed(&mut t, &mut d, down(1000.0, 1000.0, false), 1.0);
    assert_eq!(
        feed(&mut t, &mut d, up(1000.0, 1000.0), 1.0),
        Effect::Select(sel(&[]))
    );
}

#[test]
fn a_marquee_selects_only_what_it_contains_and_shift_adds() {
    let (mut d, mut t) = (two_filled(), SelectTool::default());
    feed(&mut t, &mut d, down(-20.0, -20.0, false), 1.0);
    assert_eq!(feed(&mut t, &mut d, mv(250.0, 150.0), 1.0), Effect::Redraw);
    assert_eq!(t.marquee(), Some(Rect::new(-20.0, -20.0, 250.0, 150.0)));
    // b spans 300..500, partly outside: not selected.
    assert_eq!(
        feed(&mut t, &mut d, up(250.0, 150.0), 1.0),
        Effect::Select(sel(&["a"]))
    );
    assert_eq!(t.marquee(), None);
    feed(&mut t, &mut d, down(600.0, 150.0, true), 1.0);
    feed(&mut t, &mut d, mv(280.0, -20.0), 1.0);
    assert_eq!(t.marquee(), Some(Rect::new(280.0, -20.0, 600.0, 150.0)));
    assert_eq!(
        feed(&mut t, &mut d, up(280.0, -20.0), 1.0),
        Effect::Select(sel(&["a", "b"]))
    );
}

#[test]
fn a_middle_drag_pans_in_screen_pixels() {
    let (mut d, mut t) = (two_filled(), SelectTool::default());
    let press = Pointer::Down {
        at: (0.0, 0.0),
        button: Button::Middle,
        shift: false,
        no_bind: false,
    };
    assert_eq!(feed(&mut t, &mut d, press, 2.0), Effect::None);
    assert_eq!(
        feed(&mut t, &mut d, mv(5.0, 0.0), 2.0),
        Effect::Pan {
            screen_dx: 10.0,
            screen_dy: 0.0
        }
    );
    // The app panned, so the grabbed world point (0,0) is under the pointer again; one more
    // pixel right and down reads as world (0.5, 0.5).
    assert_eq!(
        feed(&mut t, &mut d, mv(0.5, 0.5), 2.0),
        Effect::Pan {
            screen_dx: 1.0,
            screen_dy: 1.0
        }
    );
    let release = Pointer::Up {
        at: (0.5, 0.5),
        button: Button::Middle,
    };
    assert_eq!(feed(&mut t, &mut d, release, 2.0), Effect::None);
    assert!(t.is_idle());
    assert!(d.selection().is_empty());
}

#[test]
fn a_press_inside_a_selected_shape_drags_the_whole_selection() {
    // Unfilled: the press at the centre misses the outline but is inside a's bounds.
    let mut d = doc(&board_of(vec![
        rect("a", "a1", 0, 0),
        rect("b", "a2", 300, 0),
    ]));
    let mut t = SelectTool::default();
    d.select(sel(&["a", "b"]));
    assert_eq!(
        feed(&mut t, &mut d, down(100.0, 50.0, false), 1.0),
        Effect::None
    );
    feed(&mut t, &mut d, mv(120.0, 60.0), 1.0);
    let commit = Effect::Commit(Edit::Translate {
        ids: vec![id("a"), id("b")],
        dx: 20,
        dy: 10,
    });
    assert_eq!(feed(&mut t, &mut d, up(120.0, 60.0), 1.0), commit);
}

#[test]
fn releasing_on_a_selected_shape_without_dragging_selects_only_it() {
    let (mut d, mut t) = (two_filled(), SelectTool::default());
    d.select(sel(&["a", "b"]));
    assert_eq!(
        feed(&mut t, &mut d, down(100.0, 50.0, false), 1.0),
        Effect::None
    );
    assert_eq!(
        feed(&mut t, &mut d, up(100.0, 50.0), 1.0),
        Effect::Select(sel(&["a"]))
    );
}

/// The two filled shapes on a board from a newer format, which loads read-only.
fn read_only() -> Document {
    let text = newer_board(
        &write(&board_of(vec![
            filled("a", "a1", 0, 0),
            filled("b", "a2", 300, 0),
        ]))
        .unwrap(),
    );
    let d = doc_from_text(&text);
    assert!(d.is_read_only(), "a newer format must load read-only");
    d
}

#[test]
fn a_writable_board_is_not_read_only() {
    assert!(!two_filled().is_read_only());
}

#[test]
fn a_drag_on_a_read_only_board_selects_but_never_moves() {
    let (mut d, mut t) = (read_only(), SelectTool::default());
    assert_eq!(
        feed(&mut t, &mut d, down(100.0, 50.0, false), 1.0),
        Effect::Select(sel(&["a"]))
    );
    assert_eq!(feed(&mut t, &mut d, mv(140.0, 50.0), 1.0), Effect::None);
    assert_eq!(t.preview(), None);
    assert_eq!(feed(&mut t, &mut d, up(140.0, 50.0), 1.0), Effect::None);
    assert!(t.is_idle());
    assert_eq!(d.selection(), &sel(&["a"]));
}

#[test]
fn a_drag_from_inside_the_selection_on_a_read_only_board_never_moves() {
    let (mut d, mut t) = (read_only(), SelectTool::default());
    d.select(sel(&["a", "b"]));
    assert_eq!(
        feed(&mut t, &mut d, down(100.0, 50.0, false), 1.0),
        Effect::None
    );
    assert_eq!(feed(&mut t, &mut d, mv(140.0, 50.0), 1.0), Effect::None);
    assert_eq!(t.preview(), None);
    // No click-narrowing after a drag either.
    assert_eq!(feed(&mut t, &mut d, up(140.0, 50.0), 1.0), Effect::None);
    assert_eq!(d.selection(), &sel(&["a", "b"]));
}

#[test]
fn a_marquee_on_a_read_only_board_selects() {
    let (mut d, mut t) = (read_only(), SelectTool::default());
    feed(&mut t, &mut d, down(-20.0, -20.0, false), 1.0);
    assert_eq!(feed(&mut t, &mut d, mv(250.0, 150.0), 1.0), Effect::Redraw);
    assert_eq!(
        feed(&mut t, &mut d, up(250.0, 150.0), 1.0),
        Effect::Select(sel(&["a"]))
    );
}

#[test]
fn a_click_on_a_read_only_board_selects() {
    let (mut d, mut t) = (read_only(), SelectTool::default());
    assert_eq!(
        feed(&mut t, &mut d, down(400.0, 50.0, false), 1.0),
        Effect::Select(sel(&["b"]))
    );
    assert_eq!(feed(&mut t, &mut d, up(400.0, 50.0), 1.0), Effect::None);
    assert_eq!(d.selection(), &sel(&["b"]));
}

#[test]
fn a_click_inside_the_selection_off_every_shape_clears_unless_shift() {
    // Unfilled: the centre is inside a's bounds but on no outline.
    let mut d = doc(&board_of(vec![
        rect("a", "a1", 0, 0),
        rect("b", "a2", 300, 0),
    ]));
    let mut t = SelectTool::default();
    d.select(sel(&["a", "b"]));
    feed(&mut t, &mut d, down(100.0, 50.0, true), 1.0);
    assert_eq!(feed(&mut t, &mut d, up(100.0, 50.0), 1.0), Effect::None);
    assert_eq!(d.selection(), &sel(&["a", "b"]));
    assert_eq!(
        feed(&mut t, &mut d, down(100.0, 50.0, false), 1.0),
        Effect::None
    );
    assert_eq!(
        feed(&mut t, &mut d, up(100.0, 50.0), 1.0),
        Effect::Select(sel(&[]))
    );
}

#[test]
fn a_drag_released_where_it_started_redraws_and_commits_nothing() {
    let (mut d, mut t) = (two_filled(), SelectTool::default());
    feed(&mut t, &mut d, down(100.0, 50.0, false), 1.0);
    assert_eq!(feed(&mut t, &mut d, mv(140.0, 50.0), 1.0), Effect::Redraw);
    assert_eq!(feed(&mut t, &mut d, up(100.2, 49.9), 1.0), Effect::Redraw);
    assert!(t.is_idle());
    assert_eq!(d.history_len(), 0);
}

#[test]
fn a_marquee_that_picks_the_current_selection_only_redraws() {
    let (mut d, mut t) = (two_filled(), SelectTool::default());
    d.select(sel(&["a"]));
    feed(&mut t, &mut d, down(-20.0, -20.0, false), 1.0);
    feed(&mut t, &mut d, mv(250.0, 150.0), 1.0);
    assert_eq!(feed(&mut t, &mut d, up(250.0, 150.0), 1.0), Effect::Redraw);
    assert_eq!(t.marquee(), None);
}

#[test]
fn a_release_of_the_other_button_is_ignored() {
    let (mut d, mut t) = (two_filled(), SelectTool::default());
    feed(&mut t, &mut d, down(100.0, 50.0, false), 1.0);
    let middle_up = Pointer::Up {
        at: (100.0, 50.0),
        button: Button::Middle,
    };
    assert_eq!(feed(&mut t, &mut d, middle_up, 1.0), Effect::None);
    assert!(!t.is_idle());
    feed(&mut t, &mut d, up(100.0, 50.0), 1.0);
    assert!(t.is_idle());

    let press = Pointer::Down {
        at: (0.0, 0.0),
        button: Button::Middle,
        shift: false,
        no_bind: false,
    };
    feed(&mut t, &mut d, press, 1.0);
    assert_eq!(feed(&mut t, &mut d, up(0.0, 0.0), 1.0), Effect::None);
    assert!(!t.is_idle());
    assert_eq!(feed(&mut t, &mut d, middle_up, 1.0), Effect::None);
    assert!(t.is_idle());
}

#[test]
fn a_move_with_no_button_cancels_every_gesture_without_committing() {
    let lost = |x: f64, y: f64| Pointer::Move {
        at: (x, y),
        held: false,
        shift: false,
        no_bind: false,
    };
    let (mut d, mut t) = (two_filled(), SelectTool::default());
    // Pressed on a shape, before any drag: no click-narrow, nothing to redraw.
    feed(&mut t, &mut d, down(100.0, 50.0, false), 1.0);
    assert_eq!(feed(&mut t, &mut d, lost(140.0, 50.0), 1.0), Effect::None);
    assert!(t.is_idle());
    assert_eq!(feed(&mut t, &mut d, up(140.0, 50.0), 1.0), Effect::None);
    // Mid-marquee: the marquee goes and the selection stays.
    feed(&mut t, &mut d, down(-20.0, -20.0, false), 1.0);
    feed(&mut t, &mut d, mv(600.0, 150.0), 1.0);
    assert_eq!(
        feed(&mut t, &mut d, lost(600.0, 150.0), 1.0),
        Effect::Redraw
    );
    assert_eq!(t.marquee(), None);
    assert_eq!(feed(&mut t, &mut d, up(600.0, 150.0), 1.0), Effect::None);
    assert_eq!(d.selection(), &sel(&["a"]));
    assert_eq!(d.history_len(), 0);
}

#[test]
fn a_move_with_no_button_ends_a_middle_pan_and_later_moves_do_not_pan() {
    let (mut d, mut t) = (two_filled(), SelectTool::default());
    let press = Pointer::Down {
        at: (0.0, 0.0),
        button: Button::Middle,
        shift: false,
        no_bind: false,
    };
    feed(&mut t, &mut d, press, 1.0);
    assert!(matches!(
        feed(&mut t, &mut d, mv(5.0, 0.0), 1.0),
        Effect::Pan { .. }
    ));
    // The release happened outside the window: the next move arrives with nothing held.
    let lost = Pointer::Move {
        at: (9.0, 0.0),
        held: false,
        shift: false,
        no_bind: false,
    };
    assert_eq!(feed(&mut t, &mut d, lost, 1.0), Effect::None);
    assert!(t.is_idle());
    assert_eq!(feed(&mut t, &mut d, mv(20.0, 0.0), 1.0), Effect::None);
    assert!(t.is_idle());
}

/// A hachure box `h` and its unfilled twin `n` 300 below, same seed, size and stroke: `n`'s
/// bound moved up is `h`'s outline bound, so `h` needs the marquee to reach its margin past it.
#[test]
fn a_marquee_must_reach_a_line_filled_box_by_its_fill_margin() {
    let mut hatched = rect("h", "a1", 0, 0);
    if let Kind::Rect(b) = &mut hatched.kind {
        b.fill = Fill::Colour {
            colour: Colour::rgb(0xa5, 0xd8, 0xff),
            style: FillStyle::Hachure,
        };
    }
    let mut d = doc(&board_of(vec![hatched, rect("n", "a2", 0, 300)]));
    let n = d.scene().bounds_of(&id("n")).unwrap();
    // Roughness 1 doubled, plus 200 x 2^-13.
    let margin = 2.0 + 200.0 / 8192.0;
    let around = |g: f64| Rect::new(n.x0 - g, n.y0 - 300.0 - g, n.x1 + g, n.y1 - 300.0 + g);
    let mut t = SelectTool::default();
    // Zoomed in, so a press this close to the outline starts a marquee instead of a hit.
    let zoom = 100.0;
    for (g, want) in [
        (margin - 0.01, Effect::Redraw),
        (margin + 0.01, Effect::Select(sel(&["h"]))),
    ] {
        let area = around(g);
        feed(&mut t, &mut d, down(area.x0, area.y0, false), zoom);
        feed(&mut t, &mut d, mv(area.x1, area.y1), zoom);
        assert_eq!(t.marquee(), Some(area), "grown by {g}");
        assert_eq!(
            feed(&mut t, &mut d, up(area.x1, area.y1), zoom),
            want,
            "grown by {g}"
        );
    }
}
