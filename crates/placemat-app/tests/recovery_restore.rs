//! Restore: the board comes back unsaved, and its copy stays until something else holds the work.

use std::path::{Path, PathBuf};

use gpui_kit::TestAppContext;
use gpui_kit::test::TestWindowExt as _;
use placemat_app::viewer::NewBoard;
use placemat_core::board::write;

use crate::recovery_util::{
    boxes, click, copies, draw, free_names, from_file, label, leave, leave_at, put, second_click,
    shapes, shown, title, window,
};

/// `mine.board` with one box in it, and a copy of it with two.
fn edited(dir: &Path) -> (PathBuf, PathBuf) {
    let file = dir.join("mine.board");
    put(&file, &write(&boxes(1)).unwrap());
    let copy = leave(&dir.join("recovery"), boxes(2), from_file(&file));
    (file, copy)
}

#[gpui_kit::test]
fn a_restored_board_has_its_file_is_unsaved_and_keeps_its_copy(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (file, copy) = edited(dir.path());
    let folder = dir.path().join("recovery");
    let mut window = window(cx, &folder, None);
    click(&mut window, "recovery-restore");
    assert_eq!(title(&mut window), "*mine.board - Placemat");
    assert!(shown(&mut window, "recovery-offer").is_none());
    assert!(shown(&mut window, "recovery-moved").is_none());
    assert_eq!(shapes(&file), 1, "Restore wrote the file");
    assert_eq!((copies(&folder), shapes(&copy)), (vec![copy.clone()], 2));
    assert!(free_names(&folder).is_empty(), "the copy is not held");
    // Undoing everything leads back to the restored board, which the file does not hold.
    window.simulate_keystrokes("secondary-z secondary-z");
    assert_eq!(title(&mut window), "*mine.board - Placemat");
    // The file is as it was when the copy was made, so nothing is asked.
    window.simulate_keystrokes("secondary-s");
    assert!(!cx.has_pending_prompt());
    assert_eq!(title(&mut window), "mine.board - Placemat");
    assert_eq!(shapes(&file), 2);
}

#[gpui_kit::test]
fn a_file_changed_after_the_restore_is_not_replaced_unasked(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (file, _) = edited(dir.path());
    let mut window = window(cx, &dir.path().join("recovery"), None);
    click(&mut window, "recovery-restore");
    put(&file, &write(&boxes(3)).unwrap());
    window.simulate_keystrokes("secondary-s");
    window.run_until_parked();
    let (message, _) = cx.pending_prompt().unwrap();
    assert_eq!(message, "mine.board changed on disk since you opened it.");
    assert_eq!(shapes(&file), 3);
}

#[gpui_kit::test]
fn cancelling_the_question_about_the_shown_board_keeps_the_offer(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (_, copy) = edited(dir.path());
    let folder = dir.path().join("recovery");
    let mut window = window(cx, &folder, None);
    draw(&mut window);
    click(&mut window, "recovery-restore");
    let (message, _) = cx.pending_prompt().unwrap();
    assert_eq!(message, "Save changes to Untitled?");
    cx.simulate_prompt_answer("Cancel");
    assert_eq!(title(&mut window), "*Untitled - Placemat");
    assert!(copy.is_file());
    assert!(free_names(&folder).is_empty(), "let go of the lock");
    click(&mut window, "recovery-restore");
    cx.simulate_prompt_answer("Don't Save");
    assert_eq!(title(&mut window), "*mine.board - Placemat");
    assert_eq!(copies(&folder), [copy]);
}

#[gpui_kit::test]
fn a_save_that_is_not_made_keeps_the_board_and_the_offer(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (_, copy) = edited(dir.path());
    let mut window = window(cx, &dir.path().join("recovery"), None);
    draw(&mut window);
    click(&mut window, "recovery-restore");
    cx.simulate_prompt_answer("Save");
    cx.run_until_parked();
    let missing = dir.path().join("missing/x.board");
    cx.simulate_new_path_selection(|_| Some(missing));
    assert_eq!(title(&mut window), "*Untitled - Placemat");
    assert!(shown(&mut window, "board-save-error").is_some());
    assert!(label(&mut window, "recovery-offer").contains("mine.board"));
    assert!(copy.is_file());
}

#[gpui_kit::test]
fn a_copy_that_went_bad_since_the_look_is_said_to_be_unreadable(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let copy = leave_at(dir.path(), 'a', "a.board", 1);
    let mut window = window(cx, dir.path(), None);
    std::fs::write(&copy, "not a board").unwrap();
    click(&mut window, "recovery-restore");
    assert_eq!(title(&mut window), "Placemat");
    let text = label(&mut window, "recovery-offer");
    assert!(text.contains("could not be read. It is kept at"), "{text}");
    assert!(shown(&mut window, "recovery-restore").is_none());
    assert!(copy.is_file());
}

#[cfg(unix)]
#[gpui_kit::test]
fn a_copy_that_cannot_be_read_just_now_can_be_tried_again(cx: &mut TestAppContext) {
    use crate::recovery_util::mode;
    let dir = tempfile::tempdir().unwrap();
    let (_, copy) = edited(dir.path());
    let folder = dir.path().join("recovery");
    let mut window = window(cx, &folder, None);
    mode(&copy, 0o0);
    click(&mut window, "recovery-restore");
    mode(&copy, 0o600);
    assert_eq!(
        label(&mut window, "board-error"),
        format!(
            "The recovery copy of mine.board could not be read: Permission denied (os error 13). \
             It is kept at {}. Restore tries again.",
            copy.display()
        )
    );
    assert_eq!(title(&mut window), "Placemat");
    let text = label(&mut window, "recovery-offer");
    assert!(text.contains("before mine.board was saved"), "{text}");
    for button in ["recovery-restore", "recovery-discard", "recovery-later"] {
        assert!(shown(&mut window, button).is_some(), "{button}");
    }
    assert!(free_names(&folder).is_empty(), "let go of the lock");

    click(&mut window, "recovery-restore");
    assert_eq!(title(&mut window), "*mine.board - Placemat");
    assert!(shown(&mut window, "board-error").is_none());
    assert!(shown(&mut window, "recovery-offer").is_none());
    assert_eq!(copies(&folder), [copy]);
}

/// What the window says of a copy whose Restore could not read it just now.
#[cfg(unix)]
mod read_failed {
    use super::*;
    use crate::recovery_by_hand::open;
    use crate::recovery_util::mode;

    /// A window whose Restore of `copy`, the only one in `folder`, just failed that way.
    fn tried(cx: &mut TestAppContext, folder: &Path, copy: &Path) -> gpui_kit::VisualTestContext {
        let mut window = window(cx, folder, None);
        mode(copy, 0o0);
        click(&mut window, "recovery-restore");
        mode(copy, 0o600);
        let text = label(&mut window, "board-error");
        assert!(text.ends_with("Restore tries again."), "{text}");
        window
    }

    #[gpui_kit::test]
    fn it_goes_once_the_copy_is_discarded(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let copy = leave_at(dir.path(), 'a', "a.board", 1);
        let mut window = tried(cx, dir.path(), &copy);
        for (answer, stays) in [("Cancel", true), ("Discard", false)] {
            click(&mut window, "recovery-discard");
            cx.simulate_prompt_answer(answer);
            cx.run_until_parked();
            assert_eq!(copy.exists(), stays, "{answer}");
            let said = shown(&mut window, "board-error").is_some();
            assert_eq!(said, stays, "{answer}");
        }
    }

    #[gpui_kit::test]
    fn it_goes_once_the_copy_is_put_away(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let copy = leave_at(dir.path(), 'a', "a.board", 1);
        let mut window = tried(cx, dir.path(), &copy);
        click(&mut window, "recovery-later");
        assert!(shown(&mut window, "recovery-offer").is_none());
        assert!(shown(&mut window, "board-error").is_none());
        assert!(copy.is_file());
    }

    #[gpui_kit::test]
    fn it_goes_once_the_copy_proves_damaged(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let copy = leave_at(dir.path(), 'a', "a.board", 1);
        let mut window = tried(cx, dir.path(), &copy);
        std::fs::write(&copy, "not a board").unwrap();
        click(&mut window, "recovery-restore");
        assert!(shown(&mut window, "recovery-offer").is_some());
        assert!(shown(&mut window, "recovery-restore").is_none());
        assert!(shown(&mut window, "board-error").is_none());
    }

    #[gpui_kit::test]
    fn another_error_in_its_place_stays(cx: &mut TestAppContext) {
        for button in ["recovery-later", "recovery-discard"] {
            let dir = tempfile::tempdir().unwrap();
            let folder = dir.path().join("recovery");
            let copy = leave_at(&folder, 'a', "a.board", 1);
            let mut window = tried(cx, &folder, &copy);
            open(&mut window, cx, &dir.path().join("missing.board"));
            let text = label(&mut window, "board-error");
            assert!(text.contains("missing.board"), "{text}");
            click(&mut window, button);
            if cx.has_pending_prompt() {
                cx.simulate_prompt_answer("Discard");
                cx.run_until_parked();
            }
            assert!(shown(&mut window, "recovery-offer").is_none(), "{button}");
            assert_eq!(label(&mut window, "board-error"), text, "{button}");
        }
    }
}

#[gpui_kit::test]
fn a_copy_that_is_gone_ends_its_offer_and_the_next_one_shows(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    leave_at(dir.path(), 'a', "old.board", 1);
    let gone = leave_at(dir.path(), 'b', "gone.board", 2);
    let mut window = window(cx, dir.path(), None);
    std::fs::remove_file(&gone).unwrap();
    click(&mut window, "recovery-restore");
    assert_eq!(
        label(&mut window, "board-error"),
        "The recovery copy of gone.board could not be found."
    );
    assert!(label(&mut window, "recovery-offer").contains("old.board"));
}

#[gpui_kit::test]
fn a_new_board_asked_for_during_the_read_wins_and_the_offer_stays(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (_, copy) = edited(dir.path());
    let mut window = window(cx, &dir.path().join("recovery"), None);
    // Both in one turn, so the copy is still being read when the new board comes.
    window.update(|window, cx| {
        window.click("recovery-restore", cx);
        window.dispatch_action(Box::new(NewBoard), cx);
    });
    assert_eq!(title(&mut window), "Untitled - Placemat");
    assert!(copy.is_file());
    click(&mut window, "recovery-restore");
    assert_eq!(title(&mut window), "*mine.board - Placemat");
}

#[gpui_kit::test]
fn a_question_that_came_up_during_the_read_keeps_the_offer(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (_, copy) = edited(dir.path());
    let mut window = window(cx, &dir.path().join("recovery"), None);
    draw(&mut window);
    window.update(|window, cx| {
        window.click("recovery-restore", cx);
        window.dispatch_action(Box::new(NewBoard), cx);
    });
    window.run_until_parked();
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt(), "asked twice");
    assert_eq!(title(&mut window), "*Untitled - Placemat");
    assert!(copy.is_file());
    click(&mut window, "recovery-restore");
    cx.simulate_prompt_answer("Don't Save");
    assert_eq!(title(&mut window), "*mine.board - Placemat");
}

// The reload shows nothing while it reads, so Restore is pressed after every single step of it.
#[gpui_kit::test]
fn a_press_during_a_reload_does_not_stop_the_reload(cx: &mut TestAppContext) {
    let mut ignored = 0;
    for steps in 0.. {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("recovery");
        let file = dir.path().join("mine.board");
        put(&file, &write(&boxes(1)).unwrap());
        leave_at(&folder, 'a', "a.board", 1);
        let mut window = window(cx, &folder, Some(file.clone()));
        window.deactivate_window();
        put(&file, &write(&boxes(3)).unwrap());
        // Coming back to the window looks at the file at once.
        window.update(|window, _| window.activate_window());
        let settled = (0..steps).any(|_| !window.executor().tick());
        click(&mut window, "recovery-restore");
        if shown(&mut window, "recovery-offer").is_some() {
            // The offer still there means the press did nothing. The reload landed if a save has
            // nothing to ask.
            ignored += 1;
            window.simulate_keystrokes("secondary-s");
            assert!(
                !cx.has_pending_prompt(),
                "the old board stayed, {steps} steps"
            );
            assert_eq!(shapes(&file), 3, "{steps} steps");
        }
        window.update(|window, _| window.remove_window());
        cx.run_until_parked();
        if settled {
            break;
        }
    }
    assert!(ignored > 0, "no press came during the reload");
}

// The board on its way was read before the save, so its file is no longer the one it knows.
#[gpui_kit::test]
fn a_second_copy_of_the_file_just_saved_does_not_replace_it_unasked(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (file, _) = edited(dir.path());
    let folder = dir.path().join("recovery");
    leave(&folder, boxes(3), from_file(&file));
    let mut window = window(cx, &folder, None);
    click(&mut window, "recovery-restore");
    assert_eq!(title(&mut window), "*mine.board - Placemat");
    click(&mut window, "recovery-restore");
    let (message, _) = cx.pending_prompt().unwrap();
    assert_eq!(message, "Save changes to mine.board?");
    cx.simulate_prompt_answer("Save");
    assert_eq!(title(&mut window), "*mine.board - Placemat");
    assert!(!cx.has_pending_prompt());
    assert!(shown(&mut window, "recovery-offer").is_none());
    let saved = shapes(&file);
    assert!([2, 3].contains(&saved), "the save did not land: {saved}");
    window.simulate_keystrokes("secondary-s");
    window.run_until_parked();
    let (message, _) = cx.pending_prompt().expect("replaced the file unasked");
    assert_eq!(message, "mine.board changed on disk since you opened it.");
    assert_eq!(shapes(&file), saved);
    // The board shown is the other copy's, and only the answer puts it in the file.
    cx.simulate_prompt_answer("Overwrite");
    assert_eq!(title(&mut window), "mine.board - Placemat");
    assert_eq!(shapes(&file), 5 - saved);
}

// The load shows nothing while it runs, so Restore is pressed after every single step of it.
#[gpui_kit::test]
fn a_restore_pressed_while_a_file_loads_wins_over_the_file(cx: &mut TestAppContext) {
    let mut during = 0;
    for steps in 0.. {
        let dir = tempfile::tempdir().unwrap();
        edited(dir.path());
        let other = dir.path().join("other.board");
        put(&other, &write(&boxes(4)).unwrap());
        let mut window = window(cx, &dir.path().join("recovery"), None);
        window.simulate_keystrokes("secondary-o");
        window.run_until_parked();
        cx.simulate_path_prompt_response(|_| Some(vec![other]));
        let settled = (0..steps).any(|_| !window.executor().tick());
        window.update(|window, cx| window.render_frame(cx));
        let loading = window.window_title().as_deref() == Some("Placemat");
        click(&mut window, "recovery-restore");
        // An offer that is still there means the dialog was up, and the press did nothing.
        if shown(&mut window, "recovery-offer").is_none() {
            during += usize::from(loading);
            assert_eq!(title(&mut window), "*mine.board - Placemat", "{steps}");
            assert!(!cx.has_pending_prompt(), "{steps} steps");
        } else {
            assert_eq!(title(&mut window), "other.board - Placemat", "{steps}");
        }
        window.update(|window, _| window.remove_window());
        cx.run_until_parked();
        if settled {
            break;
        }
    }
    assert!(during > 0, "no press came during the load");
}

// A board restored before the next one is one more board with unsaved work.
#[gpui_kit::test]
fn a_second_restore_asks_about_the_first(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let first = leave_at(dir.path(), 'b', "first.board", 2);
    let second = leave_at(dir.path(), 'a', "second.board", 1);
    let mut window = window(cx, dir.path(), None);
    click(&mut window, "recovery-restore");
    click(&mut window, "recovery-restore");
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(copies(dir.path()), [second, first]);
}

// The next offer's buttons come up under the pointer, and nobody has read that offer yet.
#[gpui_kit::test]
fn the_second_half_of_a_double_click_leaves_the_next_offer_alone(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    leave_at(dir.path(), 'b', "first.board", 2);
    leave_at(dir.path(), 'a', "second.board", 1);
    let mut window = window(cx, dir.path(), None);
    click(&mut window, "recovery-restore");
    for id in ["recovery-restore", "recovery-discard", "recovery-later"] {
        second_click(&mut window, id);
        assert!(!cx.has_pending_prompt(), "{id} asked");
        let text = label(&mut window, "recovery-offer");
        assert!(text.contains("second.board"), "{id}: {text}");
    }
    click(&mut window, "recovery-restore");
    assert!(cx.has_pending_prompt(), "a click of its own did nothing");
}

#[cfg(unix)]
#[gpui_kit::test]
fn what_a_failed_discard_said_goes_once_the_copy_is_restored_or_gone(cx: &mut TestAppContext) {
    use crate::recovery_util::mode;
    for gone in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("recovery");
        let copy = leave_at(&folder, 'a', "a.board", 1);
        let mut window = window(cx, &folder, None);
        mode(&folder, 0o500);
        click(&mut window, "recovery-discard");
        cx.simulate_prompt_answer("Discard");
        cx.run_until_parked();
        mode(&folder, 0o700);
        assert!(shown(&mut window, "recovery-stuck").is_some(), "{gone}");
        if gone {
            std::fs::remove_file(&copy).unwrap();
        }
        click(&mut window, "recovery-restore");
        assert!(shown(&mut window, "recovery-offer").is_none(), "{gone}");
        assert_eq!(shown(&mut window, "board-error").is_some(), gone);
        assert!(shown(&mut window, "recovery-stuck").is_none(), "{gone}");
    }
}

#[gpui_kit::test]
fn the_offer_can_be_answered_from_the_keyboard(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    edited(dir.path());
    let mut window = window(cx, &dir.path().join("recovery"), None);
    window.simulate_keystrokes("tab");
    let restore = shown(&mut window, "recovery-restore").unwrap();
    assert_eq!(restore.focused(), Some(true), "not the first stop");
    window.update(|window, cx| window.press("enter", cx));
    assert_eq!(title(&mut window), "*mine.board - Placemat");
    // The restored board has the keys: its own tool keys work at once.
    window.simulate_keystrokes("secondary-n");
    assert!(cx.has_pending_prompt());
}
