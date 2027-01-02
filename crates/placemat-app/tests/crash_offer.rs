//! The row that offers an earlier run's crash report: when it comes, where it stands, and what
//! Dismiss does.

use std::time::{Duration, SystemTime};

use gpui_kit::{Role, TestAppContext};
use placemat_core::crash::SETTLED;

use crate::crash_util::{MINUTE, date, files, leave, leave_old, window};
use crate::recovery_util::{click, label, leave_at, pass, second_click, shown};

#[gpui_kit::test]
fn a_report_is_offered_at_the_next_start(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    leave_old(dir.path());
    let mut window = window(cx, dir.path(), None, None);
    let row = shown(&mut window, "crash-offer").expect("no offer");
    assert_eq!(row.role(), Some(Role::Status));
    assert_eq!(row.author_id(), Some("crash-offer"));
    let text = "Placemat crashed earlier. A report is ready.";
    assert_eq!(row.label(), Some(text));
    assert_eq!(files(dir.path()).len(), 1, "removed before an answer");
}

#[gpui_kit::test]
fn without_a_report_nothing_shows_and_no_folder_is_made(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("crashes");
    let mut window = window(cx, &folder, None, None);
    pass(&window, MINUTE);
    assert!(shown(&mut window, "crash-offer").is_none());
    assert!(!folder.exists());
}

// The Placemat that wrote it may have survived, and then takes it back.
#[gpui_kit::test]
fn a_young_report_is_offered_once_it_has_settled(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    leave(dir.path());
    let mut window = window(cx, dir.path(), None, None);
    assert!(shown(&mut window, "crash-offer").is_none(), "too early");
    pass(&window, SETTLED);
    assert!(
        shown(&mut window, "crash-offer").is_some(),
        "no second look"
    );
}

#[gpui_kit::test]
fn a_report_taken_back_meanwhile_is_not_offered(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    leave(dir.path());
    let mut window = window(cx, dir.path(), None, None);
    let [name] = files(dir.path()).try_into().unwrap();
    std::fs::remove_file(dir.path().join(name)).unwrap();
    pass(&window, SETTLED);
    assert!(shown(&mut window, "crash-offer").is_none());
}

// After the clock was set back, a report never looks settled.
#[gpui_kit::test]
fn a_report_from_the_future_waits_only_once(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    leave(dir.path());
    date(dir.path(), SystemTime::now() + 60 * MINUTE);
    let mut window = window(cx, dir.path(), None, None);
    pass(&window, SETTLED - Duration::from_millis(1));
    assert!(shown(&mut window, "crash-offer").is_none(), "too early");
    pass(&window, Duration::from_millis(1));
    assert!(shown(&mut window, "crash-offer").is_some(), "waits again");
}

#[gpui_kit::test]
fn dismiss_removes_the_row_and_the_report(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    leave_old(dir.path());
    let mut first = window(cx, dir.path(), None, None);
    assert_eq!(label(&mut first, "crash-dismiss"), "Dismiss");
    click(&mut first, "crash-dismiss");
    assert!(shown(&mut first, "crash-offer").is_none());
    assert!(files(dir.path()).is_empty());
    let mut second = window(cx, dir.path(), None, None);
    assert!(shown(&mut second, "crash-offer").is_none());
}

// Another Placemat may crash while the row waits, and nobody has seen its report.
#[gpui_kit::test]
fn dismiss_leaves_a_report_that_came_later(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    leave_old(dir.path());
    let mut window = window(cx, dir.path(), None, None);
    let offered = files(dir.path());
    leave(dir.path());
    let mut later = files(dir.path());
    later.retain(|name| !offered.contains(name));
    assert_eq!(later.len(), 1);
    click(&mut window, "crash-dismiss");
    assert_eq!(files(dir.path()), later);
}

#[gpui_kit::test]
fn an_offer_left_unanswered_comes_again_in_the_next_window(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    leave_old(dir.path());
    let mut first = window(cx, dir.path(), None, None);
    assert!(shown(&mut first, "crash-offer").is_some());
    first.update(|window, _| window.remove_window());
    cx.run_until_parked();
    assert_eq!(files(dir.path()).len(), 1, "closing is no answer");
    let mut second = window(cx, dir.path(), None, None);
    assert!(shown(&mut second, "crash-offer").is_some());
}

// A look keeps only the newest report, so one that nobody waits for must not happen.
#[gpui_kit::test]
fn a_window_closed_while_it_waits_looks_no_more(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    leave(dir.path());
    let mut window = window(cx, dir.path(), None, None);
    window.update(|window, _| window.remove_window());
    cx.run_until_parked();
    leave(dir.path());
    let both = files(dir.path());
    assert_eq!(both.len(), 2);
    cx.executor().advance_clock(SETTLED);
    cx.run_until_parked();
    assert_eq!(files(dir.path()), both);
}

// Unsaved work is read first, and what went wrong just now comes after both.
#[gpui_kit::test]
fn the_offer_stands_below_the_recovered_boards_and_above_other_notes(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (crashes, copies) = (dir.path().join("crashes"), dir.path().join("recovery"));
    leave_old(&crashes);
    leave_at(&copies, 'a', "mine.board", 1);
    let missing = dir.path().join("missing.board");
    let mut window = window(cx, &crashes, Some(&copies), Some(missing));
    let mut bounds = |id| shown(&mut window, id).expect(id).bounds();
    let (copy, crash) = (bounds("recovery-offer"), bounds("crash-offer"));
    assert!(copy.bottom() <= crash.top(), "{copy:?} {crash:?}");
    let error = bounds("board-error");
    assert!(crash.bottom() <= error.top(), "{crash:?} {error:?}");
}

// Later puts the crash row where the recovery row was, under a pointer that may click again.
#[gpui_kit::test]
fn the_second_half_of_a_double_click_answers_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    leave_old(dir.path());
    let mut window = window(cx, dir.path(), None, None);
    second_click(&mut window, "crash-dismiss");
    assert!(shown(&mut window, "crash-offer").is_some());
    assert_eq!(files(dir.path()).len(), 1);
}
