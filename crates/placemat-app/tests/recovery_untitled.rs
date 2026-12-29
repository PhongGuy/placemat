//! Boards that come back without a file: nobody chose one, or the one they had moved on.

use std::path::Path;

use gpui_kit::{Role, TestAppContext};
use placemat_app::recovery::holds;
use placemat_core::board::{Board, load, write};
use placemat_core::recovery::Origin;

use crate::recovery_util::{
    boxes, click, copies, free_names, from_file, is_free, label, leave, leave_at, put, shapes,
    shown, title, until, window,
};

const MOVED: &str = "Placemat could not confirm that mine.board is unchanged since this copy was \
                     made, so it opened as Untitled. Save it under a new name.";

const BY_HAND: &str = "This is a recovery copy, so it opened as Untitled. Save it under a new name \
                       to keep it.";

/// Presses Save on a restored board without a file and saves it to `path`.
pub fn save_new(window: &mut gpui_kit::VisualTestContext, cx: &TestAppContext, path: &Path) {
    window.simulate_keystrokes("secondary-s");
    window.run_until_parked();
    assert!(cx.did_prompt_for_new_path(), "saved without asking where");
    let path = path.to_path_buf();
    cx.simulate_new_path_selection(|_| Some(path));
    cx.run_until_parked();
}

#[gpui_kit::test]
fn a_changed_original_is_left_alone_and_the_board_asks_for_a_name(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("mine.board");
    put(&file, &write(&boxes(1)).unwrap());
    let folder = dir.path().join("recovery");
    leave(&folder, boxes(2), from_file(&file));
    put(&file, &write(&boxes(3)).unwrap());
    let mut window = window(cx, &folder, None);
    click(&mut window, "recovery-restore");
    assert_eq!(title(&mut window), "*Untitled - Placemat");
    assert_eq!(label(&mut window, "recovery-moved"), MOVED);
    let row = shown(&mut window, "recovery-moved").unwrap();
    assert_eq!(row.role(), Some(Role::Status));
    let new = dir.path().join("new.board");
    save_new(&mut window, cx, &new);
    assert_eq!(title(&mut window), "new.board - Placemat");
    assert_eq!((shapes(&file), shapes(&new)), (3, 2));
    assert!(shown(&mut window, "recovery-moved").is_none(), "still said");
}

#[gpui_kit::test]
fn a_deleted_original_is_not_written_again(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("mine.board");
    put(&file, &write(&boxes(1)).unwrap());
    let folder = dir.path().join("recovery");
    leave(&folder, boxes(2), from_file(&file));
    std::fs::remove_file(&file).unwrap();
    let mut window = window(cx, &folder, None);
    click(&mut window, "recovery-restore");
    assert_eq!(title(&mut window), "*Untitled - Placemat");
    click(&mut window, "recovery-moved-dismiss");
    assert!(shown(&mut window, "recovery-moved").is_none());
    window.simulate_keystrokes("secondary-s");
    window.run_until_parked();
    assert!(cx.did_prompt_for_new_path());
    assert!(!file.exists());
}

// Equal bytes are not enough: Save would write to a file the user never chose.
#[cfg(unix)]
#[gpui_kit::test]
fn a_link_that_leads_to_another_file_gives_no_file(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let [first, second] = ["1.board", "2.board"].map(|name| dir.path().join(name));
    for file in [&first, &second] {
        put(file, &write(&boxes(1)).unwrap());
    }
    let link = dir.path().join("mine.board");
    std::os::unix::fs::symlink(&first, &link).unwrap();
    let folder = dir.path().join("recovery");
    leave(&folder, boxes(2), from_file(&link));
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(&second, &link).unwrap();
    let mut window = window(cx, &folder, None);
    click(&mut window, "recovery-restore");
    assert_eq!(title(&mut window), "*Untitled - Placemat");
    assert_eq!(label(&mut window, "recovery-moved"), MOVED);
}

#[gpui_kit::test]
fn a_board_that_never_had_a_file_comes_back_without_a_note(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    leave(dir.path(), boxes(2), Origin::default());
    let mut window = window(cx, dir.path(), None);
    assert!(label(&mut window, "recovery-offer").contains("before an untitled board was saved"));
    click(&mut window, "recovery-restore");
    assert_eq!(title(&mut window), "*Untitled - Placemat");
    assert!(shown(&mut window, "recovery-moved").is_none());
}

#[gpui_kit::test]
fn the_note_goes_with_its_board(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    leave_at(dir.path(), 'a', "mine.board", 1);
    let mut window = window(cx, dir.path(), None);
    click(&mut window, "recovery-restore");
    assert_eq!(label(&mut window, "recovery-moved"), MOVED);
    window.simulate_keystrokes("secondary-n");
    cx.simulate_prompt_answer("Don't Save");
    assert_eq!(title(&mut window), "Untitled - Placemat");
    assert!(shown(&mut window, "recovery-moved").is_none());
}

// The banner names the copy's path, so someone will open it. A board saved there could go with
// its own offer.
#[gpui_kit::test]
fn a_copy_opened_by_hand_is_unsaved_has_no_file_and_says_why(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let copy = leave_at(dir.path(), 'a', "a.board", 1);
    let before = std::fs::read(&copy).unwrap();
    let mut window = window(cx, dir.path(), Some(copy.clone()));
    assert_eq!(title(&mut window), "*Untitled - Placemat");
    assert!(label(&mut window, "recovery-offer").contains("a.board"));
    assert_eq!(label(&mut window, "recovery-moved"), BY_HAND);
    window.simulate_keystrokes("secondary-s");
    window.run_until_parked();
    assert!(cx.did_prompt_for_new_path(), "saved over the copy");
    assert_eq!(std::fs::read(&copy).unwrap(), before);
    let mut own = Vec::new();
    until("the board gets a copy of its own", || {
        own = copies(dir.path());
        own.retain(|path| *path != copy);
        !own.is_empty()
    });
    assert_eq!(own.len(), 1, "{own:?}");
    assert!(!is_free(&own[0]), "its own copy is not held");
    let boards = [&copy, &own[0]].map(|path| load(&std::fs::read(path).unwrap()).unwrap().board);
    assert_eq!(boards[0], boards[1]);
    assert!(free_names(dir.path()).is_empty(), "no longer on offer");
}

#[cfg(unix)]
#[gpui_kit::test]
fn a_copy_opened_through_a_link_has_no_file_either(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("recovery");
    let copy = leave_at(&folder, 'a', "a.board", 1);
    let link = dir.path().join("mine.board");
    std::os::unix::fs::symlink(&copy, &link).unwrap();
    let mut window = window(cx, &folder, Some(link));
    assert_eq!(title(&mut window), "*Untitled - Placemat");
    assert_eq!(label(&mut window, "recovery-moved"), BY_HAND);
}

#[gpui_kit::test]
fn a_board_opened_from_a_subfolder_keeps_its_file(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("sub/mine.board");
    put(&file, &write(&boxes(1)).unwrap());
    let mut window = window(cx, dir.path(), Some(file));
    assert_eq!(title(&mut window), "mine.board - Placemat");
    assert!(shown(&mut window, "recovery-moved").is_none());
}

#[gpui_kit::test]
fn a_newer_copy_opened_by_hand_is_read_only_and_asks_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let copy = dir.path().join("0123456789abcdef.board");
    let text = write(&Board::new()).unwrap();
    put(&copy, &text.replacen("version=1", "version=2", 1));
    let mut window = window(cx, dir.path(), Some(copy));
    assert_eq!(title(&mut window), "Untitled - Placemat");
    assert!(shown(&mut window, "board-readonly").is_some());
    assert!(
        shown(&mut window, "recovery-moved").is_none(),
        "one row says enough"
    );
    assert!(label(&mut window, "recovery-offer").starts_with("A newer Placemat kept a copy"));
    assert!(window.simulate_close(), "asks to save what it cannot save");
}

#[test]
fn only_a_file_in_the_folder_itself_is_held() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("recovery");
    let copy = leave_at(&folder, 'a', "x.board", 1).canonicalize().unwrap();
    assert!(holds(&folder, &copy));
    assert!(!holds(&folder, &folder.canonicalize().unwrap()));
    assert!(!holds(&dir.path().join("missing"), &copy));
}
