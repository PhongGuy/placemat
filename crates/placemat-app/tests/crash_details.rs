//! The report's way out of the app: the clipboard, and the form in the browser after the whole
//! text was shown.

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Role, TestAppContext, VisualTestContext, px, size};

use crate::crash_util::{files, leave_old, report, window};
use crate::recovery_util::{click, label, pass, second_click, shown};

const IN_DIALOG: [&str; 3] = [
    "crash-report-open",
    "crash-report-copy",
    "crash-report-cancel",
];

/// The text on the clipboard.
fn copied(cx: &TestAppContext) -> Option<String> {
    cx.read_from_clipboard().and_then(|item| item.text())
}

/// Opens the dialog and waits until it has come in.
fn open_dialog(window: &mut VisualTestContext) {
    click(window, "crash-report");
    pass(window, std::time::Duration::from_secs(1));
    assert!(shown(window, "crash-report-text").is_some(), "no dialog");
}

/// Whether the dialog is gone once it has had the time to leave.
fn is_closed(window: &mut VisualTestContext) -> bool {
    shown(window, "crash-report-text");
    pass(window, std::time::Duration::from_secs(1));
    shown(window, "crash-report-text").is_none()
}

#[gpui_kit::test]
fn copy_details_copies_the_text_and_keeps_the_row(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    leave_old(dir.path());
    let mut window = window(cx, dir.path(), None, None);
    assert_eq!(label(&mut window, "crash-copy"), "Copy details");
    click(&mut window, "crash-copy");
    assert_eq!(copied(cx), Some(report().text()));
    assert_eq!(label(&mut window, "crash-copy"), "Copied");
    assert!(
        files(dir.path()).is_empty(),
        "offered again at the next start"
    );
    // Something else may have been copied since.
    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("other".to_owned()));
    click(&mut window, "crash-copy");
    assert_eq!(copied(cx), Some(report().text()));
}

#[gpui_kit::test]
fn the_dialog_shows_the_whole_text_before_anything_leaves(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    leave_old(dir.path());
    let mut window = window(cx, dir.path(), None, None);
    assert_eq!(label(&mut window, "crash-report"), "Report on GitHub");
    open_dialog(&mut window);
    let text = shown(&mut window, "crash-report-text").unwrap();
    assert_eq!(text.role(), Some(Role::Label));
    assert_eq!(text.label(), Some(report().text().as_str()));
    // Screen readers take a label's words from its value.
    assert_eq!(text.value(), text.label());
    let sends = "Your browser sends this text to GitHub to fill in the form. Nothing is posted \
                 until you submit it.";
    let line = shown(&mut window, "crash-report-sends").unwrap();
    assert_eq!((line.label(), line.value()), (Some(sends), Some(sends)));
    let names = IN_DIALOG.map(|id| label(&mut window, id));
    assert_eq!(names, ["Open GitHub", "Copy details", "Cancel"]);
    assert_eq!(cx.opened_url(), None);
    assert_eq!(copied(cx), None);
    assert_eq!(files(dir.path()).len(), 1);
}

#[gpui_kit::test]
fn open_github_opens_the_form_and_keeps_the_row(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    leave_old(dir.path());
    let mut window = window(cx, dir.path(), None, None);
    open_dialog(&mut window);
    click(&mut window, "crash-report-open");
    assert_eq!(cx.opened_url(), Some(report().issue_url()));
    assert!(is_closed(&mut window));
    assert!(
        files(dir.path()).is_empty(),
        "offered again at the next start"
    );
    // The browser may not have come up, so the same report can be taken there again.
    open_dialog(&mut window);
}

#[gpui_kit::test]
fn copying_in_the_dialog_leaves_it_open(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    leave_old(dir.path());
    let mut window = window(cx, dir.path(), None, None);
    open_dialog(&mut window);
    click(&mut window, "crash-report-copy");
    assert_eq!(copied(cx), Some(report().text()));
    assert_eq!(label(&mut window, "crash-report-copy"), "Copied");
    assert!(!is_closed(&mut window));
    assert!(files(dir.path()).is_empty());
}

#[gpui_kit::test]
fn cancel_and_escape_change_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    leave_old(dir.path());
    let mut window = window(cx, dir.path(), None, None);
    open_dialog(&mut window);
    click(&mut window, "crash-report-cancel");
    assert!(is_closed(&mut window));
    open_dialog(&mut window);
    window.simulate_keystrokes("escape");
    assert!(is_closed(&mut window));
    assert!(shown(&mut window, "crash-offer").is_some());
    assert_eq!(files(dir.path()).len(), 1);
    assert_eq!((cx.opened_url(), copied(cx)), (None, None));
}

// Don't show again takes the offer away while the dialog is opening.
#[gpui_kit::test]
fn an_open_dialog_still_gives_the_report_it_shows(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    leave_old(dir.path());
    let mut window = window(cx, dir.path(), None, None);
    window.update(|window, cx| {
        window.click("crash-never", cx);
        window.click("crash-report", cx);
    });
    pass(&window, std::time::Duration::from_secs(1));
    assert!(shown(&mut window, "crash-offer").is_none());
    let text = shown(&mut window, "crash-report-text").expect("no dialog");
    assert_eq!(text.label(), Some(report().text().as_str()));
    click(&mut window, "crash-report-copy");
    assert_eq!(copied(cx), Some(report().text()));
    click(&mut window, "crash-report-open");
    assert_eq!(cx.opened_url(), Some(report().issue_url()));
    assert_eq!(files(dir.path()), ["off"]);
}

/// Presses `key` on whatever has the focus.
fn press(window: &mut VisualTestContext, key: &str) {
    window.update(|window, cx| window.press(key, cx));
    window.run_until_parked();
}

/// Whether the button `id` has the focus.
fn has_focus(window: &mut VisualTestContext, id: &'static str) -> bool {
    shown(window, id).and_then(|button| button.focused()) == Some(true)
}

// Whoever presses Return twice has not read the text yet.
#[gpui_kit::test]
fn return_twice_sends_nothing_and_goes_back_to_the_row(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    leave_old(dir.path());
    let mut window = window(cx, dir.path(), None, None);
    window.simulate_keystrokes("tab");
    for leave in ["enter", "escape"] {
        assert!(has_focus(&mut window, "crash-report"), "before {leave}");
        press(&mut window, "enter");
        assert!(shown(&mut window, "crash-report-text").is_some());
        press(&mut window, leave);
        assert_eq!(cx.opened_url(), None, "{leave}");
        assert!(is_closed(&mut window), "{leave}");
        assert_eq!(files(dir.path()).len(), 1, "{leave}");
    }
    assert!(has_focus(&mut window, "crash-report"));
}

#[gpui_kit::test]
fn the_form_can_be_reached_from_the_keyboard(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    leave_old(dir.path());
    let mut window = window(cx, dir.path(), None, None);
    open_dialog(&mut window);
    assert!(has_focus(&mut window, "crash-report-cancel"));
    for id in IN_DIALOG {
        window.simulate_keystrokes("tab");
        assert!(has_focus(&mut window, id), "{id}");
    }
    window.simulate_keystrokes("tab");
    press(&mut window, "enter");
    assert_eq!(cx.opened_url(), Some(report().issue_url()));
    assert!(is_closed(&mut window));
}

// The first half opened the dialog, and the second lands beside it.
#[gpui_kit::test]
fn a_double_click_leaves_the_dialog_open(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    leave_old(dir.path());
    let mut window = window(cx, dir.path(), None, None);
    click(&mut window, "crash-report");
    second_click(&mut window, "crash-report");
    assert!(!is_closed(&mut window));
}

#[gpui_kit::test]
fn the_dialog_fits_the_smallest_window(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    leave_old(dir.path());
    let mut window = window(cx, dir.path(), None, None);
    window.simulate_resize(size(px(480.), px(320.)));
    open_dialog(&mut window);
    for id in IN_DIALOG {
        let button = shown(&mut window, id).expect(id).bounds();
        let inside = button.right() <= px(480.) && button.bottom() <= px(320.);
        assert!(inside, "{id} {button:?}");
    }
}
