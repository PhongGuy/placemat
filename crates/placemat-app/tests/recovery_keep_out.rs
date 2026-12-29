//! No board is saved among the recovery copies, where it could go with an offer.

use std::path::Path;

use gpui_kit::{Role, TestAppContext, VisualTestContext};

use crate::recovery_util::{copies, draw, is_free, label, leave_at, shapes, shown, title, window};

const REFUSED: &str = "This folder holds Placemat's recovery copies, which are removed when they \
                       are no longer needed. Save the board in another folder.";

/// Answers the save dialog that is up with `path`.
fn pick(window: &mut VisualTestContext, cx: &TestAppContext, path: &Path) {
    window.run_until_parked();
    assert!(cx.did_prompt_for_new_path(), "did not ask where");
    let path = path.to_path_buf();
    cx.simulate_new_path_selection(|_| Some(path));
    cx.run_until_parked();
}

/// Saves the shown board, which has no file, to `path`.
fn save_to(window: &mut VisualTestContext, cx: &TestAppContext, path: &Path) {
    window.simulate_keystrokes("secondary-s");
    pick(window, cx, path);
}

#[gpui_kit::test]
fn a_save_onto_a_copy_is_refused_and_one_elsewhere_lands(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("recovery");
    let copy = leave_at(&folder, 'a', "a.board", 1);
    let before = std::fs::read(&copy).unwrap();
    let mut window = window(cx, &folder, None);
    draw(&mut window);
    save_to(&mut window, cx, &copy);
    assert_eq!(label(&mut window, "board-save-error"), REFUSED);
    assert_eq!(title(&mut window), "*Untitled - Placemat");
    assert_eq!(std::fs::read(&copy).unwrap(), before);
    assert!(label(&mut window, "recovery-offer").contains("a.board"));
    assert!(!is_free(&copy), "let go of the lock");
    let new = dir.path().join("new.board");
    save_to(&mut window, cx, &new);
    assert_eq!(title(&mut window), "new.board - Placemat");
    assert!(shown(&mut window, "board-save-error").is_none());
    assert_eq!(shapes(&new), 1);
}

#[gpui_kit::test]
fn a_new_name_among_the_copies_is_refused(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let copy = leave_at(dir.path(), 'a', "a.board", 1);
    let mut window = window(cx, dir.path(), None);
    draw(&mut window);
    save_to(&mut window, cx, &dir.path().join("mine.board"));
    assert_eq!(label(&mut window, "board-save-error"), REFUSED);
    assert_eq!(title(&mut window), "*Untitled - Placemat");
    assert_eq!(copies(dir.path()), [copy]);
}

#[cfg(unix)]
#[gpui_kit::test]
fn a_link_that_leads_to_a_copy_is_refused(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("recovery");
    let copy = leave_at(&folder, 'a', "a.board", 1);
    let before = std::fs::read(&copy).unwrap();
    let link = dir.path().join("mine.board");
    std::os::unix::fs::symlink(&copy, &link).unwrap();
    let mut window = window(cx, &folder, None);
    draw(&mut window);
    save_to(&mut window, cx, &link);
    assert_eq!(label(&mut window, "board-save-error"), REFUSED);
    assert_eq!(title(&mut window), "*Untitled - Placemat");
    assert_eq!(std::fs::read(&copy).unwrap(), before);
    assert!(!is_free(&copy), "let go of the lock");
}

// The board has a file here, so no dialog asks where: its own path has come to lead to a copy.
#[cfg(unix)]
#[gpui_kit::test]
fn a_save_through_a_link_moved_to_a_copy_is_refused(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("recovery");
    let copy = leave_at(&folder, 'a', "a.board", 1);
    let before = std::fs::read(&copy).unwrap();
    let [file, link] = ["1.board", "mine.board"].map(|name| dir.path().join(name));
    std::fs::copy(&copy, &file).unwrap();
    std::os::unix::fs::symlink(&file, &link).unwrap();
    let mut window = window(cx, &folder, Some(link.clone()));
    assert_eq!(title(&mut window), "mine.board - Placemat");
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(&copy, &link).unwrap();
    window.simulate_keystrokes("secondary-s");
    assert_eq!(label(&mut window, "board-save-error"), REFUSED);
    assert!(!cx.has_pending_prompt(), "offers to save there anyway");
    assert_eq!(std::fs::read(&copy).unwrap(), before);
}

#[gpui_kit::test]
fn a_close_that_waits_for_a_refused_save_keeps_the_window(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let mut window = window(cx, dir.path(), None);
    draw(&mut window);
    assert!(!window.simulate_close(), "closed without asking");
    cx.simulate_prompt_answer("Save");
    let new = dir.path().join("mine.board");
    pick(&mut window, cx, &new);
    assert_eq!(cx.windows().len(), 1, "the window closed");
    assert_eq!(label(&mut window, "board-save-error"), REFUSED);
    assert_eq!(title(&mut window), "*Untitled - Placemat");
    assert!(!new.exists());
}

#[gpui_kit::test]
fn a_subfolder_of_the_recovery_folder_takes_a_board(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let sub = dir.path().join("sub");
    std::fs::create_dir(&sub).unwrap();
    let mut window = window(cx, dir.path(), None);
    draw(&mut window);
    save_to(&mut window, cx, &sub.join("mine.board"));
    assert_eq!(title(&mut window), "mine.board - Placemat");
    assert!(shown(&mut window, "board-save-error").is_none());
}

// An image over a copy would take the work with it, and could go like any copy later.
#[gpui_kit::test]
fn an_export_among_the_copies_is_refused_and_one_elsewhere_lands(cx: &mut TestAppContext) {
    for (keys, name) in [("secondary-e", "x.svg"), ("secondary-shift-e", "x.png")] {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("recovery");
        let copy = leave_at(&folder, 'a', "a.board", 1);
        let before = std::fs::read(&copy).unwrap();
        let mut window = window(cx, &folder, None);
        draw(&mut window);
        let new = folder.join(name);
        for target in [&copy, &new] {
            window.simulate_keystrokes(keys);
            pick(&mut window, cx, target);
            assert_eq!(label(&mut window, "board-export-note"), REFUSED, "{name}");
            let note = shown(&mut window, "board-export-note").unwrap();
            assert_eq!(note.role(), Some(Role::Alert));
            assert!(shown(&mut window, "board-export-progress").is_none());
            assert_eq!(std::fs::read(&copy).unwrap(), before, "{name}");
            assert!(!new.exists(), "{name}");
        }
        let elsewhere = dir.path().join(name);
        window.simulate_keystrokes(keys);
        pick(&mut window, cx, &elsewhere);
        assert!(shown(&mut window, "board-export-note").is_none(), "{name}");
        assert!(elsewhere.is_file(), "{name}");
    }
}

// An export goes on without its window, and then nothing is left to say why it was refused.
#[gpui_kit::test]
fn an_export_that_outlives_its_window_spares_the_copies_too(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let copy = leave_at(dir.path(), 'a', "a.board", 1);
    let before = std::fs::read(&copy).unwrap();
    let mut window = window(cx, dir.path(), None);
    draw(&mut window);
    window.simulate_keystrokes("secondary-e");
    window.run_until_parked();
    window.update(|window, _| window.remove_window());
    let picked = copy.clone();
    cx.simulate_new_path_selection(|_| Some(picked));
    cx.run_until_parked();
    assert_eq!(std::fs::read(&copy).unwrap(), before);
}
