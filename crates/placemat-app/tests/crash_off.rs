//! Turning crash reports off for good, and on again from the start screen.

use gpui_kit::{Role, TestAppContext, px, size};
#[cfg(unix)]
use placemat_core::crash::is_on;
use placemat_core::crash::turn;

use crate::crash_util::{files, leave_old, window};
use crate::recovery_util::{click, label, shown};

#[gpui_kit::test]
fn dont_show_again_turns_reports_off_and_turn_on_brings_them_back(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    leave_old(dir.path());
    let mut first = window(cx, dir.path(), None, None);
    assert!(shown(&mut first, "crash-off").is_none(), "off already");
    assert_eq!(label(&mut first, "crash-never"), "Don't show again");
    click(&mut first, "crash-never");
    assert!(shown(&mut first, "crash-offer").is_none());
    assert_eq!(files(dir.path()), ["off"]);
    assert_eq!(label(&mut first, "crash-off"), "Crash reports are off.");

    let mut second = window(cx, dir.path(), None, None);
    let note = shown(&mut second, "crash-off").expect("not said at the next start");
    assert_eq!(note.role(), Some(Role::Label));
    assert_eq!(note.value(), note.label());
    assert_eq!(label(&mut second, "crash-turn-on"), "Turn on");
    click(&mut second, "crash-turn-on");
    assert!(shown(&mut second, "crash-off").is_none());
    assert!(shown(&mut second, "crash-turn-on").is_none());
    assert!(files(dir.path()).is_empty());
}

#[gpui_kit::test]
fn all_four_buttons_fit_the_smallest_window_below_the_text(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    leave_old(dir.path());
    let mut window = window(cx, dir.path(), None, None);
    let wide = shown(&mut window, "crash-offer").unwrap().bounds();
    window.simulate_resize(size(px(480.), px(320.)));
    let row = shown(&mut window, "crash-offer").unwrap().bounds();
    assert!(row.right() <= px(480.), "{row:?}");
    assert!(row.size.height > wide.size.height, "nothing wrapped");
    let ids = ["crash-report", "crash-copy", "crash-dismiss", "crash-never"];
    for id in ids {
        let button = shown(&mut window, id).expect(id).bounds();
        assert!(button.is_contained_within(&row), "{id} {button:?} {row:?}");
    }
}

// It belongs to the start screen: over a board it would only be in the way.
#[gpui_kit::test]
fn an_open_board_hides_that_reports_are_off(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    turn(dir.path(), false).unwrap();
    let mut window = window(cx, dir.path(), None, None);
    assert!(shown(&mut window, "crash-off").is_some());
    window.simulate_keystrokes("secondary-n");
    assert!(shown(&mut window, "crash-off").is_none());
}

// A folder that is not empty cannot be removed as a file, on any system.
#[gpui_kit::test]
fn a_switch_that_stays_off_is_said_beside_turn_on(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("off/inside")).unwrap();
    let mut window = window(cx, dir.path(), None, None);
    click(&mut window, "crash-turn-on");
    let text = label(&mut window, "crash-off");
    let start = "Crash reports are off. Crash reports could not be turned on: ";
    assert!(text.starts_with(start), "{text}");
    assert!(shown(&mut window, "crash-turn-on").is_some());
    std::fs::remove_dir_all(dir.path().join("off")).unwrap();
    click(&mut window, "crash-turn-on");
    assert!(shown(&mut window, "crash-off").is_none(), "no second try");
}

#[cfg(unix)]
#[gpui_kit::test]
fn a_switch_that_cannot_be_made_is_said_in_the_row(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (folder, moved) = (dir.path().join("crashes"), dir.path().join("moved"));
    leave_old(&folder);
    let mut window = window(cx, &folder, None, None);
    // A link in the folder's place is refused, and reports stay on.
    std::fs::rename(&folder, &moved).unwrap();
    std::os::unix::fs::symlink(&moved, &folder).unwrap();
    click(&mut window, "crash-never");
    assert!(is_on(&folder));
    let text = label(&mut window, "crash-offer");
    let start = "Placemat crashed earlier. A report is ready. Crash reports could not be turned \
                 off: ";
    assert!(text.starts_with(start), "{text}");
    assert!(shown(&mut window, "crash-off").is_none(), "says it is off");
    std::fs::remove_file(&folder).unwrap();
    std::fs::rename(&moved, &folder).unwrap();
    click(&mut window, "crash-never");
    assert!(shown(&mut window, "crash-offer").is_none(), "no second try");
    assert_eq!(files(&folder), ["off"]);
}

// Turning off fails here, but what stands in the folder's place keeps every report away.
#[cfg(unix)]
#[gpui_kit::test]
fn an_error_while_reports_are_off_all_the_same_is_not_told(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("crashes");
    leave_old(&folder);
    let mut window = window(cx, &folder, None, None);
    std::fs::remove_dir_all(&folder).unwrap();
    std::fs::write(&folder, "in its place").unwrap();
    assert!(turn(&folder, false).is_err() && !is_on(&folder));
    click(&mut window, "crash-never");
    assert!(shown(&mut window, "crash-offer").is_none());
    assert_eq!(label(&mut window, "crash-off"), "Crash reports are off.");
}
