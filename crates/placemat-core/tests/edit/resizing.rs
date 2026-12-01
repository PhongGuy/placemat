//! Resizing through the handles: the gesture, its draft, the one commit, and the cancels.

use placemat_core::board::{Element, Kind, Point, Size};
use placemat_core::edit::{
    Button, Document, Edit, Effect, Geometry, Handle, Pointer, Tools, handles,
};

use crate::board_util::ALL_KINDS;
use crate::create::{feed, left, mv, tools, up};
use crate::util::{STUB, doc_from_text, id, sel, text};

/// The second rect of `ALL_KINDS`: at 480 120, size 200 100.
pub const RECT: &str = "7hWc4nRd";
pub const RECT_LINES: &str = "at 480 120\n    seed 288140027\n    size 200 100";

/// `ALL_KINDS` with `ids` selected.
pub fn selected(ids: &[&str]) -> Document {
    let mut d = doc_from_text(ALL_KINDS);
    d.select(sel(ids));
    d
}

/// Where handle `h` of the tools' handle target sits at `zoom`.
pub fn spot(d: &Document, t: &Tools, h: Handle, zoom: f64) -> (f64, f64) {
    let e = t.handle_target(d).expect("a handle target");
    handles(e, zoom)
        .into_iter()
        .find(|(k, _)| *k == h)
        .expect("that handle")
        .1
}

/// Presses handle `h` at zoom 1, moves by `by` with `shift` and releases there, applying a
/// commit as the app does; returns the release's effect.
pub fn drag(t: &mut Tools, d: &mut Document, h: Handle, by: (f64, f64), shift: bool) -> Effect {
    let (x, y) = spot(d, t, h, 1.0);
    feed(t, d, left(x, y), 1.0);
    feed(t, d, mv(x + by.0, y + by.1, shift), 1.0);
    feed(t, d, up(x + by.0, y + by.1), 1.0)
}

/// The box of a box element.
pub fn draft_box(e: &Element) -> (Point, Size) {
    if let Kind::Rect(b) | Kind::Ellipse(b) | Kind::Diamond(b) = &e.kind {
        return (b.at, b.size);
    }
    panic!("not a box: {:?}", e.kind)
}

/// The box of element `i` on the board.
pub fn box_of(d: &Document, i: &str) -> (Point, Size) {
    draft_box(d.board().get(&id(i)).expect("on the board"))
}

/// The effect that commits element `i`'s box as `at`, `size`.
pub fn resize_box(i: &str, at: (i32, i32), size: (i32, i32)) -> Effect {
    Effect::Commit(Edit::Resize {
        id: id(i),
        geometry: Geometry::Box {
            at: Point::new(at.0, at.1),
            size: Size::new(size.0, size.1),
        },
    })
}

#[test]
fn the_south_east_handle_changes_only_the_size_line() {
    let (mut t, mut d) = (tools(), selected(&[RECT]));
    let effect = drag(&mut t, &mut d, Handle::Se, (60.0, 40.0), false);
    assert_eq!(effect, resize_box(RECT, (480, 120), (260, 140)));
    let want = ALL_KINDS.replacen(
        RECT_LINES,
        "at 480 120\n    seed 288140027\n    size 260 140",
        1,
    );
    assert_eq!(text(&d), want);
    assert_eq!(d.history_len(), 1);
    assert_eq!(d.selection(), &sel(&[RECT]));
    assert!(d.undo(&STUB));
    assert_eq!(text(&d), ALL_KINDS);
}

#[test]
fn the_north_west_handle_changes_at_and_size() {
    let (mut t, mut d) = (tools(), selected(&[RECT]));
    let effect = drag(&mut t, &mut d, Handle::Nw, (-40.0, -20.0), false);
    assert_eq!(effect, resize_box(RECT, (440, 100), (240, 120)));
    let want = ALL_KINDS.replacen(
        RECT_LINES,
        "at 440 100\n    seed 288140027\n    size 240 120",
        1,
    );
    assert_eq!(text(&d), want);
    assert!(d.undo(&STUB));
    assert_eq!(text(&d), ALL_KINDS);
}

#[test]
fn each_handle_moves_only_its_own_edges() {
    for (h, at, size) in [
        (Handle::Nw, (490, 130), (190, 90)),
        (Handle::N, (480, 130), (200, 90)),
        (Handle::Ne, (480, 130), (210, 90)),
        (Handle::E, (480, 120), (210, 100)),
        (Handle::Se, (480, 120), (210, 110)),
        (Handle::S, (480, 120), (200, 110)),
        (Handle::Sw, (490, 120), (190, 110)),
        (Handle::W, (490, 120), (190, 100)),
    ] {
        let (mut t, mut d) = (tools(), selected(&[RECT]));
        drag(&mut t, &mut d, h, (10.0, 10.0), false);
        let want = (Point::new(at.0, at.1), Size::new(size.0, size.1));
        assert_eq!(box_of(&d, RECT), want, "{h:?}");
    }
}

#[test]
fn the_draft_follows_the_pointer_from_the_base_while_the_board_waits() {
    let (mut t, mut d) = (tools(), selected(&[RECT]));
    let (x, y) = spot(&d, &t, Handle::Se, 1.0);
    assert_eq!(feed(&mut t, &mut d, left(x, y), 1.0), Effect::None);
    assert!(!t.is_idle());
    assert!(t.resizing().is_none(), "no draft before the threshold");
    assert_eq!(
        feed(&mut t, &mut d, mv(x + 60.0, y + 40.0, false), 1.0),
        Effect::Redraw
    );
    assert_eq!(
        draft_box(t.resizing().unwrap()),
        (Point::new(480, 120), Size::new(260, 140))
    );
    assert_eq!(
        t.handle_target(&d),
        t.resizing(),
        "the handles follow the draft"
    );
    assert_eq!(text(&d), ALL_KINDS, "the preview never touches the board");
    feed(&mut t, &mut d, mv(x + 10.0, y + 10.0, false), 1.0);
    assert_eq!(
        draft_box(t.resizing().unwrap()),
        (Point::new(480, 120), Size::new(210, 110))
    );
    // The release decides the result, wherever the last move was.
    let effect = feed(&mut t, &mut d, up(x + 30.0, y), 1.0);
    assert_eq!(effect, resize_box(RECT, (480, 120), (230, 100)));
    assert!(t.is_idle());
    assert!(t.resizing().is_none());
    assert_eq!(d.history_len(), 1);
    assert_eq!(
        draft_box(t.handle_target(&d).unwrap()),
        (Point::new(480, 120), Size::new(230, 100))
    );
}

#[test]
fn a_handle_drag_waits_for_four_screen_pixels() {
    let (mut t, mut d) = (tools(), selected(&[RECT]));
    let (x, y) = spot(&d, &t, Handle::Se, 1.0);
    feed(&mut t, &mut d, left(x, y), 1.0);
    assert_eq!(
        feed(&mut t, &mut d, mv(x + 2.0, y + 2.0, false), 1.0),
        Effect::None
    );
    assert!(t.resizing().is_none());
    assert_eq!(
        feed(&mut t, &mut d, up(x + 2.0, y + 2.0), 1.0),
        Effect::None
    );
    assert!(t.is_idle());
    assert_eq!(d.history_len(), 0);
    assert_eq!(
        d.selection(),
        &sel(&[RECT]),
        "a click on a handle keeps the selection"
    );
    // At zoom 2, two world units are four screen pixels.
    let (x, y) = spot(&d, &t, Handle::Se, 2.0);
    feed(&mut t, &mut d, left(x, y), 2.0);
    assert_eq!(
        feed(&mut t, &mut d, mv(x + 2.0, y, false), 2.0),
        Effect::Redraw
    );
    assert!(t.resizing().is_some());
}

#[test]
fn a_drag_back_to_the_start_records_nothing() {
    let (mut t, mut d) = (tools(), selected(&[RECT]));
    let (x, y) = spot(&d, &t, Handle::Se, 1.0);
    feed(&mut t, &mut d, left(x, y), 1.0);
    feed(&mut t, &mut d, mv(x + 50.0, y, false), 1.0);
    assert_eq!(feed(&mut t, &mut d, up(x, y), 1.0), Effect::Redraw);
    assert_eq!(d.history_len(), 0);
    assert!(!d.is_dirty());
}

#[test]
fn handles_need_exactly_one_selected_element_on_a_writable_board() {
    let t = tools();
    assert!(t.handle_target(&selected(&[])).is_none());
    assert!(t.handle_target(&selected(&[RECT, "3kTq8wZp"])).is_none());
    let d = selected(&[RECT]);
    assert_eq!(t.handle_target(&d).map(|e| e.id.clone()), Some(id(RECT)));
    let mut ro = doc_from_text(&ALL_KINDS.replacen("version=0", "version=1", 1));
    ro.select(sel(&[RECT]));
    assert!(ro.is_read_only());
    assert!(t.handle_target(&ro).is_none());
}

#[test]
fn a_shift_press_on_a_handle_still_resizes() {
    let (mut t, mut d) = (tools(), selected(&[RECT]));
    let (x, y) = spot(&d, &t, Handle::Se, 1.0);
    let press = Pointer::Down {
        at: (x, y),
        button: Button::Left,
        shift: true,
    };
    assert_eq!(feed(&mut t, &mut d, press, 1.0), Effect::None);
    assert_eq!(d.selection(), &sel(&[RECT]));
    feed(&mut t, &mut d, mv(x + 60.0, y + 40.0, false), 1.0);
    assert!(t.resizing().is_some());
}

/// A Se resize of `RECT` with its draft showing, and where the pointer is.
fn mid_resize() -> (Tools, Document, (f64, f64)) {
    let (mut t, mut d) = (tools(), selected(&[RECT]));
    let (x, y) = spot(&d, &t, Handle::Se, 1.0);
    feed(&mut t, &mut d, left(x, y), 1.0);
    feed(&mut t, &mut d, mv(x + 60.0, y + 40.0, false), 1.0);
    assert!(t.resizing().is_some(), "the drag passed the threshold");
    (t, d, (x + 60.0, y + 40.0))
}

/// The gesture is gone without a trace, and a late release does nothing.
fn assert_dropped(t: &mut Tools, d: &mut Document, at: (f64, f64)) {
    assert!(t.is_idle(), "the gesture ended");
    assert!(t.resizing().is_none(), "the draft is gone");
    assert_eq!(text(d), ALL_KINDS, "the board is untouched");
    assert_eq!(d.history_len(), 0, "no history");
    assert_eq!(d.selection(), &sel(&[RECT]), "the selection stays");
    assert_eq!(
        feed(t, d, up(at.0, at.1), 1.0),
        Effect::None,
        "the late release does nothing"
    );
}

#[test]
fn escape_mid_resize_commits_nothing() {
    let (mut t, mut d, at) = mid_resize();
    assert_eq!(t.escape(&d), Effect::Redraw);
    assert_dropped(&mut t, &mut d, at);
}

#[test]
fn abandon_mid_resize_commits_nothing() {
    let (mut t, mut d, at) = mid_resize();
    assert_eq!(t.abandon(&d), Effect::Redraw);
    assert_dropped(&mut t, &mut d, at);
}

#[test]
fn a_lost_release_mid_resize_commits_nothing() {
    let (mut t, mut d, at) = mid_resize();
    let lost = Pointer::Move {
        at,
        held: false,
        shift: false,
    };
    assert_eq!(feed(&mut t, &mut d, lost, 1.0), Effect::Redraw);
    assert_dropped(&mut t, &mut d, at);
}

#[test]
fn escape_before_the_threshold_just_ends_the_press() {
    let (mut t, mut d) = (tools(), selected(&[RECT]));
    let (x, y) = spot(&d, &t, Handle::Se, 1.0);
    feed(&mut t, &mut d, left(x, y), 1.0);
    assert_eq!(t.escape(&d), Effect::None);
    assert!(t.is_idle());
    assert_eq!(d.selection(), &sel(&[RECT]));
}

#[test]
fn a_press_where_a_handle_would_be_does_not_resize_without_handles() {
    let mut ro = doc_from_text(&ALL_KINDS.replacen("version=0", "version=1", 1));
    ro.select(sel(&[RECT]));
    for mut d in [ro, selected(&[RECT, "3kTq8wZp"])] {
        let e = d.board().get(&id(RECT)).unwrap();
        let (x, y) = handles(e, 1.0)
            .into_iter()
            .find(|(k, _)| *k == Handle::Se)
            .unwrap()
            .1;
        let mut t = tools();
        feed(&mut t, &mut d, left(x, y), 1.0);
        feed(&mut t, &mut d, mv(x + 60.0, y + 40.0, false), 1.0);
        assert!(t.resizing().is_none());
        let effect = feed(&mut t, &mut d, up(x + 60.0, y + 40.0), 1.0);
        assert!(
            !matches!(effect, Effect::Commit(Edit::Resize { .. })),
            "{effect:?}"
        );
    }
}
