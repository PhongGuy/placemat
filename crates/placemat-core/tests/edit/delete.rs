//! Deleting, selection around edits, the scene following them, unknown data kept, read-only refused.

use placemat_core::board::{load, write};
use placemat_core::edit::EditError;
use placemat_core::scene::Scene;

use crate::board_util::ALL_KINDS;
use crate::document::{delete, translate};
use crate::util::{STUB, arrow, board_of, bound, doc, doc_from_text, free, id, rect, sel, text};

#[test]
fn undo_and_redo_restore_the_selection_around_an_edit() {
    let mut d = doc(&board_of(vec![
        rect("a", "a1", 0, 0),
        rect("b", "a2", 400, 0),
    ]));
    d.select(sel(&["a", "b"]));
    d.apply(delete(&["a"]), &STUB).unwrap();
    assert_eq!(d.selection(), &sel(&["b"]));
    d.undo(&STUB);
    assert_eq!(d.selection(), &sel(&["a", "b"]));
    d.redo(&STUB);
    assert_eq!(d.selection(), &sel(&["b"]));
}

#[test]
fn delete_frees_bound_arrows_where_they_were_drawn() {
    let before = board_of(vec![
        rect("a", "a1", 0, 0),
        arrow("x", "a2", bound("a", 10_000, 5_000), free(500, 50)),
    ]);
    let mut d = doc(&before);
    d.apply(delete(&["a"]), &STUB).unwrap();
    // Anchor (1.0, 0.5) on the (0,0)-(200,100) box is (200, 50); the tip sits five units right.
    let expected = board_of(vec![arrow("x", "a2", free(205, 50), free(500, 50))]);
    assert_eq!(text(&d), write(&expected).unwrap());
    d.undo(&STUB);
    assert_eq!(text(&d), write(&before).unwrap());
}

#[test]
fn a_deleted_target_frees_the_end_at_its_painted_tip() {
    let mut d = doc_from_text(ALL_KINDS);
    let x = d.board().get(&id("9rLm2xQe")).unwrap();
    let tip = Scene::draft(x, d.board(), &STUB).origin;
    d.apply(delete(&["3kTq8wZp"]), &STUB).unwrap();
    let after = text(&d);
    let want = format!("    from {} {}\n", tip.0.round(), tip.1.round());
    assert!(after.contains(&want), "{want:?} in {after}");
    assert!(after.contains("    from 285 170\n"), "{after}");
}

#[test]
fn a_read_only_board_refuses_every_edit() {
    let newer = write(&board_of(vec![rect("a", "a1", 0, 0)]))
        .unwrap()
        .replacen("version=0", "version=1", 1);
    assert!(load(newer.as_bytes()).is_ok());
    let mut d = doc_from_text(&newer);
    let before = d.board().clone();
    d.select(sel(&["a"]));
    assert_eq!(d.selection(), &sel(&["a"]));
    assert!(matches!(
        d.apply(translate(&["a"], 1, 0), &STUB),
        Err(EditError::ReadOnly)
    ));
    assert!(matches!(
        d.apply(delete(&["a"]), &STUB),
        Err(EditError::ReadOnly)
    ));
    assert_eq!(d.history_len(), 0);
    assert_eq!(d.board(), &before);
}

#[test]
fn the_scene_follows_every_edit() {
    let mut d = doc(&board_of(vec![
        rect("a", "a1", 0, 0),
        rect("b", "a2", 400, 0),
    ]));
    d.apply(translate(&["a"], 50, 0), &STUB).unwrap();
    d.apply(delete(&["b"]), &STUB).unwrap();
    let fresh = placemat_core::scene::Scene::build(d.board(), &STUB);
    let ids = |s: &placemat_core::scene::Scene| {
        let all = placemat_core::scene::Rect::new(-1e9, -1e9, 1e9, 1e9);
        s.visible(all)
            .map(|v| (v.id.to_string(), v.bounds))
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(d.scene()), ids(&fresh));
    d.undo(&STUB);
    assert!(d.scene().bounds_of(&id("b")).is_some());
}

#[test]
fn selection_is_not_an_undo_step_and_keeps_redo() {
    let mut d = doc(&board_of(vec![rect("a", "a1", 0, 0)]));
    d.apply(translate(&["a"], 1, 1), &STUB).unwrap();
    d.undo(&STUB);
    d.select(sel(&["a"]));
    assert!(d.redo(&STUB));
    assert_eq!(d.history_len(), 1);
}

#[test]
fn select_drops_ids_not_on_the_board() {
    let mut d = doc(&board_of(vec![rect("a", "a1", 0, 0)]));
    d.select(sel(&["a", "ghost"]));
    assert_eq!(d.selection(), &sel(&["a"]));
}

#[test]
fn delete_and_undo_keep_unknown_properties() {
    let base = write(&board_of(vec![rect("a", "a1", 0, 0)])).unwrap();
    let with_unknown = base.replacen("    z \"a1\"", "    wobble 3\n    z \"a1\"", 1);
    assert_ne!(with_unknown, base);
    let mut d = doc_from_text(&with_unknown);
    assert_eq!(text(&d), with_unknown, "the unknown line round-trips");
    d.apply(delete(&["a"]), &STUB).unwrap();
    d.undo(&STUB);
    assert_eq!(text(&d), with_unknown);
}
