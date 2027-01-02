//! The offer of a crash report through the real app: the row, the dialog and the start screen in
//! both appearances and at the smallest size. Each launch looks only into its own data dir, and the
//! headless host records a link instead of opening it.

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::dirty::shapes;
use common::kept::{
    click, data_dir, launch_wide, leave_report, look_wide, name, polled, put, report, shows,
};
use common::{Pilot, WINDOW_W, find_node, launch_args, node, rect};
use serde_json::json;

const ROW: [&str; 4] = ["crash-report", "crash-copy", "crash-dismiss", "crash-never"];
const DIALOG: [&str; 4] = [
    "crash-report-text",
    "crash-report-open",
    "crash-report-copy",
    "crash-report-cancel",
];

fn files(folder: &Path) -> Vec<PathBuf> {
    let files = std::fs::read_dir(folder).into_iter().flatten();
    files.map(|file| file.unwrap().path()).collect()
}

/// Waits until `folder` holds `n` files, as the app works there in the background.
async fn holds(folder: &Path, n: usize) {
    for _ in 0..100 {
        if files(folder).len() == n {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("not {n} files: {:?}", files(folder));
}

async fn gone(pilot: &Pilot, id: &str) {
    let args = json!({"target": {"id": [id]}, "gone": true});
    pilot.ok("wait", args).await;
}

/// Saves a screenshot for a person to look at.
async fn shoot(pilot: &Pilot, shot: &str) {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{shot}.png"));
    pilot.ok("screenshot", json!({"save_to": path})).await;
}

/// Opens the dialog with Return, past the three buttons of one recovered board, and waits until it
/// has come in, since a click meanwhile would miss.
async fn open_by_key(pilot: &Pilot) {
    for key in ["tab", "tab", "tab", "tab", "enter"] {
        pilot.ok("key", json!({"keys": key})).await;
    }
    shows(pilot, "crash-report-text").await;
    pilot.ok("wait", json!({"ms": 500})).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_report_is_offered_shown_copied_and_dismissed() {
    for appearance in ["light", "dark"] {
        let pilot = Pilot::start().await;
        let data = data_dir(&pilot).await;
        let crashes = data.join("crashes");
        leave_report(&crashes);
        put(&data, 'a', "mine.board", 12, &shapes(&["a", "b"]));
        launch_wide(&pilot, appearance, WINDOW_W).await;
        shows(&pilot, "recovery-offer").await;
        let tree = shows(&pilot, "crash-offer").await;
        let text = "Placemat crashed earlier. A report is ready.";
        assert_eq!(name(&tree, "crash-offer"), text);
        let (copy, crash) = (
            rect(node(&tree, "recovery-offer")),
            rect(node(&tree, "crash-offer")),
        );
        assert!(copy.1 + copy.3 <= crash.1, "{copy:?} {crash:?}");
        let shot = format!("crash-offer-{appearance}");
        look_wide(&pilot, WINDOW_W, "crash-offer", &ROW, &shot).await;

        open_by_key(&pilot).await;
        let tree = pilot.ok("tree", json!({})).await;
        assert_eq!(name(&tree, "crash-report-text"), report().text());
        shoot(&pilot, &format!("crash-dialog-{appearance}")).await;
        holds(&crashes, 1).await;
        click(&pilot, "crash-report-copy").await;
        let clip = pilot.ok("clipboard", json!({})).await;
        assert_eq!(clip["text"], json!(report().text()));
        holds(&crashes, 0).await;
        // The host only records the link.
        click(&pilot, "crash-report-open").await;
        gone(&pilot, "crash-report-text").await;
        shoot(&pilot, &format!("crash-copied-{appearance}")).await;

        click(&pilot, "crash-dismiss").await;
        gone(&pilot, "crash-offer").await;
        node(&pilot.ok("tree", json!({})).await, "recovery-offer");
        pilot.ok("close", json!({})).await;
        pilot.assert_bus_untouched();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_offer_and_its_dialog_fit_the_smallest_window() {
    let (width, height) = (480.0, 320.0);
    for appearance in ["light", "dark"] {
        let pilot = Pilot::start().await;
        let data = data_dir(&pilot).await;
        leave_report(&data.join("crashes"));
        put(&data, 'a', "mine.board", 12, &shapes(&["a", "b"]));
        let mut args = launch_args("headless");
        args["width"] = json!(width);
        args["height"] = json!(height);
        args["keep_data"] = json!(true);
        args["appearance"] = json!(appearance);
        pilot.ok("launch", args).await;
        shows(&pilot, "recovery-offer").await;
        shows(&pilot, "crash-offer").await;
        let shot = format!("crash-small-offer-{appearance}");
        look_wide(&pilot, width, "crash-offer", &ROW, &shot).await;
        open_by_key(&pilot).await;
        shoot(&pilot, &format!("crash-small-dialog-{appearance}")).await;
        let tree = pilot.ok("tree", json!({})).await;
        for id in &DIALOG[1..] {
            let b = rect(node(&tree, id));
            assert!(b.0 >= 0.0 && b.0 + b.2 <= width, "{id} {b:?}");
            assert!(b.1 >= 0.0 && b.1 + b.3 <= height, "{id} {b:?}");
        }
        // Cancel has the focus, so a second Return sends nothing.
        pilot.ok("key", json!({"keys": "enter"})).await;
        gone(&pilot, "crash-report-text").await;
        holds(&data.join("crashes"), 1).await;
        click(&pilot, "crash-never").await;
        let tree = shows(&pilot, "crash-off").await;
        shoot(&pilot, &format!("crash-small-off-{appearance}")).await;
        for id in ["open-board", "crash-off", "crash-turn-on"] {
            let b = rect(node(&tree, id));
            assert!(b.0 >= 0.0 && b.0 + b.2 <= width, "{id} {b:?}");
            assert!(b.1 >= 0.0 && b.1 + b.3 <= height, "{id} {b:?}");
        }
        pilot.ok("close", json!({})).await;
        pilot.assert_bus_untouched();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn reports_are_turned_off_and_on_again_over_a_restart() {
    for appearance in ["light", "dark"] {
        let pilot = Pilot::start().await;
        let data = data_dir(&pilot).await;
        let crashes = data.join("crashes");
        leave_report(&crashes);
        launch_wide(&pilot, appearance, WINDOW_W).await;
        shows(&pilot, "crash-offer").await;
        click(&pilot, "crash-never").await;
        gone(&pilot, "crash-offer").await;
        assert_eq!(files(&crashes), [crashes.join("off")]);
        pilot.ok("close", json!({"keep_data": true})).await;

        launch_wide(&pilot, appearance, WINDOW_W).await;
        let tree = shows(&pilot, "crash-off").await;
        assert_eq!(name(&tree, "crash-off"), "Crash reports are off.");
        shoot(&pilot, &format!("crash-off-{appearance}")).await;
        click(&pilot, "crash-turn-on").await;
        gone(&pilot, "crash-off").await;
        let tree = pilot.ok("tree", json!({})).await;
        assert!(find_node(&tree, "crash-turn-on").is_none(), "{tree}");
        holds(&crashes, 0).await;
        pilot.ok("close", json!({})).await;
        pilot.assert_bus_untouched();
    }
}

/// The names of the threads of the process `pid`.
fn threads(pid: u64) -> Vec<String> {
    let tasks = std::fs::read_dir(format!("/proc/{pid}/task")).unwrap();
    tasks
        .filter_map(|task| std::fs::read_to_string(task.unwrap().path().join("comm")).ok())
        .map(|name| name.trim_end().to_owned())
        .collect()
}

// The installed app's own start: `main` installs the hook, whose helper is a thread of this name,
// and looks in the folder the environment names, which is the sandbox's.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a session window; runs in the local make pilot-check"]
async fn the_app_itself_has_the_hook_and_offers_a_report_in_a_session() {
    let pilot = Pilot::start().await;
    let launched = pilot.ok("launch", launch_args("session")).await;
    polled(&pilot, "open-board").await;
    let names = threads(launched["host_pid"].as_u64().unwrap());
    assert!(names.iter().any(|name| name == "crash-report"), "{names:?}");
    let closed = pilot.ok("close", json!({"keep_data": true})).await;
    let data = PathBuf::from(closed["data_dir"].as_str().unwrap());
    let state = data.parent().unwrap().join("home/.local/state");
    leave_report(&state.join("dev.placemat.app/crashes"));

    let mut args = launch_args("session");
    args["keep_data"] = json!(true);
    pilot.ok("launch", args).await;
    let tree = polled(&pilot, "crash-offer").await;
    let text = "Placemat crashed earlier. A report is ready.";
    assert_eq!(name(&tree, "crash-offer"), text);
}
