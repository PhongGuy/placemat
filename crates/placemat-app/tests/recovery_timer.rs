//! The copies the window makes of its unsaved board, every two seconds and only when needed.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use gpui_kit::{Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px};
use placemat_core::board::{read_file_stamped, write};
use placemat_core::recovery::Origin;

use crate::recovery_by_hand::settle;
use crate::recovery_letting_go::{gone, restored};
use crate::recovery_untitled::save_new;
use crate::recovery_util::{
    boxes, click, copies, draw, draw_box, from_file, is_free, leave, pass, put, shapes, shown,
    title, window,
};

/// Lets one turn of the timer pass and waits for the copy it asks for.
pub fn turn(window: &VisualTestContext, cx: &TestAppContext) {
    pass(window, Duration::from_secs(2));
    settle(cx);
}

/// The one copy in `folder`, which must be there and locked.
pub fn only(folder: &Path) -> PathBuf {
    let [copy] = copies(folder).try_into().expect("not one copy");
    assert!(!is_free(&copy), "the copy is not held");
    copy
}

fn changed(path: &Path) -> SystemTime {
    std::fs::metadata(path).unwrap().modified().unwrap()
}

/// The last line of `copy`, which says where its board came from.
fn origin(copy: &Path) -> String {
    let text = std::fs::read_to_string(copy).unwrap();
    text.lines().last().unwrap().to_owned()
}

/// How the last line of a copy names the bytes of the file at `path`.
fn base(path: &Path) -> String {
    let (_, stamp) = read_file_stamped(path).unwrap();
    format!("\"base\":\"{}\"", stamp.sha256())
}

/// `mine.board` with one box in `dir`, open, and the recovery folder beside it.
pub fn opened(cx: &mut TestAppContext, dir: &Path) -> (VisualTestContext, PathBuf, PathBuf) {
    let file = dir.join("mine.board");
    put(&file, &write(&boxes(1)).unwrap());
    let folder = dir.join("recovery");
    let mut window = window(cx, &folder, Some(file.clone()));
    assert_eq!(title(&mut window), "mine.board - Placemat", "not open");
    (window, file, folder)
}

#[gpui_kit::test]
fn an_edit_is_copied_within_one_turn_and_an_unchanged_board_only_once(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("recovery");
    let mut window = window(cx, &folder, None);
    draw(&mut window);
    assert_eq!(copies(&folder), [] as [PathBuf; 0], "no turn has passed");
    turn(&window, cx);
    let copy = only(&folder);
    assert_eq!(shapes(&copy), 1);
    let line = origin(&copy);
    assert!(line.contains("\"name\":null,\"path\":null"), "{line}");

    let first = changed(&copy);
    std::thread::sleep(Duration::from_millis(50));
    for _ in 0..3 {
        turn(&window, cx);
    }
    assert_eq!(changed(&copy), first, "written again for nothing");

    draw_box(&mut window);
    turn(&window, cx);
    assert_eq!(only(&folder), copy, "not the same entry");
    assert_eq!(shapes(&copy), 2);
}

#[gpui_kit::test]
fn a_board_with_nothing_unsaved_makes_no_folder(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (mut window, _, folder) = opened(cx, dir.path());
    turn(&window, cx);
    window.simulate_keystrokes("secondary-n");
    assert_eq!(title(&mut window), "Untitled - Placemat");
    turn(&window, cx);
    assert!(!folder.exists());
}

#[gpui_kit::test]
fn undo_to_the_saved_state_lets_go_and_redo_copies_again(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (mut window, _, folder) = opened(cx, dir.path());
    draw_box(&mut window);
    turn(&window, cx);
    let copy = only(&folder);
    window.simulate_keystrokes("secondary-z");
    assert_eq!(title(&mut window), "mine.board - Placemat");
    turn(&window, cx);
    gone(&copy);
    window.simulate_keystrokes("secondary-shift-z");
    assert_eq!(title(&mut window), "*mine.board - Placemat");
    turn(&window, cx);
    assert_eq!(shapes(&only(&folder)), 2);
}

#[gpui_kit::test]
fn a_stroke_or_an_open_text_does_not_hold_up_the_edit_before_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("recovery");
    let mut window = window(cx, &folder, None);
    draw(&mut window);
    window.simulate_keystrokes("p");
    let (from, to) = (point(px(500.), px(300.)), point(px(600.), px(380.)));
    window.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
    window.simulate_mouse_move(to, MouseButton::Left, Modifiers::default());
    turn(&window, cx);
    let copy = only(&folder);
    assert_eq!(shapes(&copy), 1);
    window.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
    turn(&window, cx);
    assert_eq!(shapes(&copy), 2, "the finished stroke is missing");

    draw_box(&mut window);
    window.simulate_keystrokes("enter");
    window.simulate_input("half a word");
    turn(&window, cx);
    assert_eq!(shapes(&copy), 3);
    let held = || std::fs::read_to_string(&copy).unwrap();
    assert!(!held().contains("half a word"), "copied before it was done");
    window.simulate_keystrokes("escape");
    turn(&window, cx);
    assert!(
        held().contains("half a word"),
        "the finished text is missing"
    );
}

// The stamp is the one the user accepted, so a restored board never replaces a version of the file
// that nobody has seen.
#[gpui_kit::test]
fn the_copy_names_its_file_and_follows_what_the_user_accepted(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (mut window, file, folder) = opened(cx, dir.path());
    let before = base(&file);
    draw_box(&mut window);
    turn(&window, cx);
    let copy = only(&folder);
    let line = origin(&copy);
    assert!(
        line.contains("\"name\":\"mine.board\",\"path\":\""),
        "{line}"
    );
    assert!(line.contains(&before), "{line}");

    put(&file, &write(&boxes(3)).unwrap());
    let after = base(&file);
    turn(&window, cx);
    assert!(cx.has_pending_prompt(), "the change was not seen");
    turn(&window, cx);
    let line = origin(&copy);
    assert!(line.contains(&before), "nobody accepted it: {line}");
    cx.simulate_prompt_answer("Keep my changes");
    turn(&window, cx);
    // No edit was made, and the copy still has to follow.
    assert!(origin(&copy).contains(&after), "{}", origin(&copy));
    assert_eq!(shapes(&copy), 2);
}

#[gpui_kit::test]
fn a_restored_board_without_its_file_keeps_its_name_until_it_is_saved(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("mine.board");
    put(&file, &write(&boxes(1)).unwrap());
    let folder = dir.path().join("recovery");
    let copy = leave(&folder, boxes(2), from_file(&file));
    put(&file, &write(&boxes(3)).unwrap());
    let mut window = window(cx, &folder, None);
    click(&mut window, "recovery-restore");
    assert_eq!(title(&mut window), "*Untitled - Placemat");
    turn(&window, cx);
    assert_eq!(only(&folder), copy, "not the restored entry");
    let line = origin(&copy);
    assert!(
        line.contains("\"name\":\"mine.board\",\"path\":null"),
        "{line}"
    );

    save_new(&mut window, cx, &dir.path().join("new.board"));
    assert_eq!(title(&mut window), "new.board - Placemat");
    draw_box(&mut window);
    turn(&window, cx);
    let line = origin(&only(&folder));
    assert!(
        line.contains("\"name\":\"new.board\",\"path\":\""),
        "{line}"
    );
}

// The name belongs to the board it was restored with, not to the window.
#[gpui_kit::test]
fn a_new_board_after_a_restored_one_has_no_name(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("mine.board");
    put(&file, &write(&boxes(1)).unwrap());
    let folder = dir.path().join("recovery");
    leave(&folder, boxes(2), from_file(&file));
    put(&file, &write(&boxes(3)).unwrap());
    let mut window = window(cx, &folder, None);
    click(&mut window, "recovery-restore");
    window.simulate_keystrokes("secondary-n");
    window.run_until_parked();
    cx.simulate_prompt_answer("Don't Save");
    window.run_until_parked();
    draw_box(&mut window);
    turn(&window, cx);
    let line = origin(&only(&folder));
    assert!(line.contains("\"name\":null,\"path\":null"), "{line}");
}

// At no step is the shown board's work in no file, or its entry free for another window.
#[gpui_kit::test]
fn a_removal_that_fails_never_reaches_the_restored_boards_entry(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("recovery");
    let mine = leave(&folder, boxes(2), Origin::default());
    let mut window = window(cx, &folder, None);
    draw(&mut window);
    turn(&window, cx);
    let mut made = copies(&folder);
    made.retain(|copy| *copy != mine);
    let [old] = made.try_into().expect("no copy of the drawn board");
    // Something in the copy's place cannot be removed as a file, on every system.
    let text = std::fs::read(&old).unwrap();
    std::fs::remove_file(&old).unwrap();
    std::fs::create_dir(&old).unwrap();

    click(&mut window, "recovery-restore");
    cx.simulate_prompt_answer("Don't Save");
    window.run_until_parked();
    draw_box(&mut window);
    for _ in 0..2 {
        turn(&window, cx);
        assert_eq!(shapes(&mine), 3, "the adopted entry was not renewed");
        assert!(!is_free(&mine), "the adopted entry is not held");
        assert!(old.is_dir());
    }
    assert!(shown(&mut window, "recovery-stuck").is_some());
    std::fs::remove_dir(&old).unwrap();
    std::fs::write(&old, text).unwrap();
    turn(&window, cx);
    gone(&old);
    assert_eq!(only(&folder), mine);
    assert_eq!(shapes(&mine), 3);
}

#[gpui_kit::test]
fn a_copy_opened_by_hand_is_renewed_in_the_entry_it_got(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let copy = leave(dir.path(), boxes(2), Origin::default());
    let mut window = window(cx, dir.path(), Some(copy.clone()));
    settle(cx);
    let own = |folder: &Path| {
        let mut own = copies(folder);
        own.retain(|path| *path != copy);
        let [own] = own.try_into().expect("not one copy of its own");
        own
    };
    let first = own(dir.path());
    draw_box(&mut window);
    turn(&window, cx);
    assert_eq!(own(dir.path()), first);
    assert_eq!((shapes(&first), shapes(&copy)), (3, 2));
}

// It counts as unsaved, but this build cannot write it, and saying so every session helps nobody.
#[gpui_kit::test]
fn a_newer_board_whose_file_vanished_is_skipped_without_an_error(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("newer.board");
    let text = write(&boxes(1)).unwrap();
    put(&file, &text.replacen("version=1", "version=2", 1));
    let folder = dir.path().join("recovery");
    let mut window = window(cx, &folder, Some(file.clone()));
    assert!(shown(&mut window, "board-readonly").is_some());
    std::fs::remove_file(&file).unwrap();
    for _ in 0..3 {
        turn(&window, cx);
    }
    assert_eq!(title(&mut window), "*newer.board - Placemat");
    assert!(!folder.exists(), "tried to copy it");
    assert!(shown(&mut window, "recovery-error").is_none());
}

/// Edits `mine.board`, saves it without confirmation before any turn, and restores the copy the
/// next turn makes in an app of its own, with the save on disk or, when not `held`, the file
/// before, as a power cut can leave either.
#[cfg(unix)]
fn restored_after_an_unconfirmed_save(cx: &mut TestAppContext, held: bool) {
    let dir = tempfile::tempdir().unwrap();
    let (mut window, file, folder) = opened(cx, dir.path());
    let old = std::fs::read(&file).unwrap();
    draw_box(&mut window);
    crate::recovery_letting_go::unconfirmed::save(&mut window, dir.path());
    turn(&window, cx);
    let copy = only(&folder);
    assert_eq!(shapes(&copy), 2, "held: {held}");
    assert!(origin(&copy).contains(&base(&file)), "{}", origin(&copy));

    // The next start, which finds the same copy and no lock on it.
    let later = dir.path().join("later");
    std::fs::create_dir(&later).unwrap();
    std::fs::copy(&copy, later.join("0123456789abcdef.board")).unwrap();
    if !held {
        std::fs::write(&file, &old).unwrap();
    }
    let on_disk = std::fs::read(&file).unwrap();
    let mut next = cx.new_app();
    let mut window = crate::recovery_util::window(&mut next, &later, None);
    click(&mut window, "recovery-restore");
    let expected = ["*Untitled - Placemat", "*mine.board - Placemat"][usize::from(held)];
    assert_eq!(title(&mut window), expected, "held: {held}");
    let moved = shown(&mut window, "recovery-moved").is_some();
    assert_eq!(moved, !held, "held: {held}");
    assert_eq!(std::fs::read(&file).unwrap(), on_disk, "the file changed");
    next.quit();
}

#[cfg(unix)]
#[gpui_kit::test]
fn an_unconfirmed_save_that_held_is_restored_with_its_file(cx: &mut TestAppContext) {
    restored_after_an_unconfirmed_save(cx, true);
}

#[cfg(unix)]
#[gpui_kit::test]
fn an_unconfirmed_save_that_did_not_hold_is_restored_as_untitled(cx: &mut TestAppContext) {
    restored_after_an_unconfirmed_save(cx, false);
}

#[cfg(unix)]
#[gpui_kit::test]
fn a_turn_keeps_the_copy_of_a_save_that_was_not_confirmed(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (mut window, copy) = crate::recovery_letting_go::unconfirmed::saved(cx, dir.path());
    for _ in 0..3 {
        turn(&window, cx);
        assert_eq!(shapes(&copy), 2, "removed, or not as it was");
        assert!(!is_free(&copy), "let go of");
    }
    draw_box(&mut window);
    turn(&window, cx);
    assert_eq!(shapes(&copy), 3);
    window.simulate_keystrokes("secondary-s");
    assert_eq!(title(&mut window), "mine.board - Placemat");
    gone(&copy);
}

// The flag is of one save: the next board starts without it.
#[cfg(unix)]
#[gpui_kit::test]
fn an_unconfirmed_save_does_not_count_for_the_next_board(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (mut window, copy) = crate::recovery_letting_go::unconfirmed::saved(cx, dir.path());
    draw(&mut window);
    turn(&window, cx);
    gone(&copy);
    let copy = only(copy.parent().unwrap());
    window.simulate_keystrokes("secondary-z");
    assert_eq!(title(&mut window), "Untitled - Placemat");
    turn(&window, cx);
    gone(&copy);
}

#[gpui_kit::test]
fn a_confirmed_save_lets_go_and_the_next_edit_is_copied(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (mut window, file, copy) = restored(cx, dir.path());
    turn(&window, cx);
    window.simulate_keystrokes("secondary-s");
    assert_eq!(title(&mut window), "mine.board - Placemat");
    gone(&copy);
    turn(&window, cx);
    assert_eq!(copies(copy.parent().unwrap()), [] as [PathBuf; 0]);
    draw_box(&mut window);
    turn(&window, cx);
    assert_eq!(shapes(&only(copy.parent().unwrap())), 3);
    assert_eq!(shapes(&file), 2);
}

// Naming the file a moved link leads to would let a restored board save over it unasked.
#[cfg(unix)]
#[gpui_kit::test]
fn a_moved_link_does_not_change_the_target_the_copy_names(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let (a, b, link) = (
        root.join("a.board"),
        root.join("b.board"),
        root.join("mine.board"),
    );
    put(&a, &write(&boxes(1)).unwrap());
    put(&b, &write(&boxes(3)).unwrap());
    std::os::unix::fs::symlink(&a, &link).unwrap();
    let folder = root.join("recovery");
    let mut window = window(cx, &folder, Some(link.clone()));
    draw_box(&mut window);
    turn(&window, cx);
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(&b, &link).unwrap();
    turn(&window, cx);
    assert!(cx.has_pending_prompt(), "the change was not seen");
    cx.simulate_prompt_answer("Keep my changes");
    turn(&window, cx);
    let line = origin(&only(&folder));
    assert!(line.contains(&base(&b)), "not accepted: {line}");
    assert!(
        line.contains(&format!("\"target\":\"{}\"", a.display())),
        "{line}"
    );
}

// A confirmed save ends what an unconfirmed one began.
#[cfg(unix)]
#[gpui_kit::test]
fn a_confirmed_save_after_an_unconfirmed_one_is_not_copied(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (mut window, copy) = crate::recovery_letting_go::unconfirmed::saved(cx, dir.path());
    draw_box(&mut window);
    window.simulate_keystrokes("secondary-s");
    assert_eq!(title(&mut window), "mine.board - Placemat");
    turn(&window, cx);
    assert_eq!(copies(copy.parent().unwrap()), [] as [PathBuf; 0]);
}

// The quit's copy still names the file, so Restore opens the board with it.
#[gpui_kit::test]
fn the_last_copy_names_its_file_and_base(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (mut window, file, folder) = opened(cx, dir.path());
    draw_box(&mut window);
    cx.quit();
    let line = origin(&only(&folder));
    assert!(
        line.contains("\"name\":\"mine.board\",\"path\":\""),
        "{line}"
    );
    assert!(line.contains(&base(&file)), "{line}");
}

// Each life starts from the copy that the one before it left.
#[gpui_kit::test]
fn work_restored_and_edited_survives_another_crash_until_its_save(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (mut window, file, folder) = opened(cx, dir.path());
    draw_box(&mut window);
    turn(&window, cx);
    let mut from = only(&folder);
    let mut n = 2;
    for life in 0..2 {
        let next_folder = dir.path().join(format!("life{life}"));
        std::fs::create_dir(&next_folder).unwrap();
        let copy = next_folder.join("0123456789abcdef.board");
        std::fs::copy(&from, &copy).unwrap();
        let mut next = cx.new_app();
        let mut window = crate::recovery_util::window(&mut next, &next_folder, None);
        click(&mut window, "recovery-restore");
        assert_eq!(title(&mut window), "*mine.board - Placemat", "life {life}");
        draw_box(&mut window);
        n += 1;
        turn(&window, &next);
        assert_eq!(only(&next_folder), copy, "not the one entry");
        assert_eq!(shapes(&copy), n);
        if life == 1 {
            window.simulate_keystrokes("secondary-s");
            assert_eq!(title(&mut window), "mine.board - Placemat");
            turn(&window, &next);
            gone(&copy);
            assert_eq!(shapes(&file), n);
        }
        from = copy;
        next.quit();
    }
}
