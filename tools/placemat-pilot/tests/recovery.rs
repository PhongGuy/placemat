//! The recovery copies through the real app: every row in both appearances, and copies that
//! outlive an app that was killed.

mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use common::dirty::{shapes, title_is};
use common::{Pilot, find_node, launch_args, leaves, node, rect};
use placemat_core::board::{load, read_file_stamped};
use placemat_core::recovery::{Keeper, Origin, Status};
use serde_json::{Value, json};

/// Starts the app once, so that there is a data dir to leave copies in, and closes it again.
/// Returns that dir, canonical, as the app's own paths are.
async fn data_dir(pilot: &Pilot) -> PathBuf {
    pilot.ok("launch", launch_args("headless")).await;
    let closed = pilot.ok("close", json!({"keep_data": true})).await;
    std::fs::canonicalize(closed["data_dir"].as_str().unwrap()).unwrap()
}

/// Launches in `appearance`, `width` wide, on the kept data dir, and gives what the pilot says.
async fn launch_wide(pilot: &Pilot, appearance: &str, width: f64) -> Value {
    let mut args = launch_args("headless");
    args["width"] = json!(width);
    args["keep_data"] = json!(true);
    args["appearance"] = json!(appearance);
    pilot.ok("launch", args).await
}

/// Launches in `appearance` on the kept data dir.
async fn launch(pilot: &Pilot, appearance: &str) -> Value {
    launch_wide(pilot, appearance, common::WINDOW_W).await
}

/// Leaves a copy of the board `text`, that came from `origin`, as an app that was killed does.
fn leave(data: &Path, text: &str, origin: Origin) {
    let keeper = Keeper::new(Some(data.join("recovery")));
    let board = load(text.as_bytes()).unwrap().board;
    let copied = keeper.finish(Some((board, origin)), Duration::from_secs(20));
    assert_eq!(copied, Status::Idle, "no copy was made");
}

fn from_file(path: &Path) -> Origin {
    let (_, base) = read_file_stamped(path).unwrap();
    Origin::of_file(path.to_path_buf(), base.target().to_path_buf(), base)
}

/// Writes the copy `digit` with a last line naming `name`, as made `minutes` ago.
fn put(data: &Path, digit: char, name: &str, minutes: u64, text: &str) -> PathBuf {
    let folder = data.join("recovery");
    std::fs::create_dir_all(&folder).unwrap();
    let copy = folder.join(format!("{}.board", String::from(digit).repeat(16)));
    // Half a minute more, so that the age cannot change while the test looks at it.
    let age = Duration::from_secs(minutes * 60 + 30);
    let made = SystemTime::now() - age;
    let time = made
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let line = format!(
        "// placemat-recovery {{\"version\":1,\"name\":\"{name}\",\"path\":null,\"target\":null,\
         \"base\":null,\"time\":{time}}}\n"
    );
    std::fs::write(&copy, format!("{text}{line}")).unwrap();
    copy
}

fn copies(data: &Path) -> usize {
    let files = std::fs::read_dir(data.join("recovery"))
        .into_iter()
        .flatten();
    files
        .filter(|f| f.as_ref().unwrap().path().extension() == Some("board".as_ref()))
        .count()
}

/// The file's identity, which changes when an atomic save replaces it.
fn inode(file: &Path) -> u64 {
    use std::os::unix::fs::MetadataExt as _;
    std::fs::metadata(file).unwrap().ino()
}

/// The tree once the row `id` is there.
async fn shows(pilot: &Pilot, id: &str) -> Value {
    pilot
        .ok(
            "tree",
            json!({"wait_for": {"id": [id]}, "timeout_ms": 10_000}),
        )
        .await
}

async fn click(pilot: &Pilot, id: &str) {
    pilot.ok("click", json!({"target": {"id": [id]}})).await;
}

fn name<'a>(tree: &'a Value, id: &str) -> &'a str {
    node(tree, id)["name"].as_str().unwrap()
}

/// Saves a screenshot for a person to look at, and checks that the row `id` lies in the window
/// with its buttons inside it.
async fn look(pilot: &Pilot, id: &str, buttons: &[&str], shot: &str) {
    look_wide(pilot, common::WINDOW_W, id, buttons, shot).await;
}

/// [`look`] in a window `width` wide.
async fn look_wide(pilot: &Pilot, width: f64, id: &str, buttons: &[&str], shot: &str) {
    let tree = pilot.ok("tree", json!({})).await;
    let row = rect(node(&tree, id));
    assert!(row.0 >= 0.0 && row.0 + row.2 <= width, "{row:?}");
    for button in buttons {
        let b = rect(node(&tree, button));
        assert!(b.0 >= row.0 && b.0 + b.2 <= row.0 + row.2, "{button} {b:?}");
        assert!(b.1 >= row.1 && b.1 + b.3 <= row.1 + row.3, "{button} {b:?}");
    }
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{shot}.png"));
    pilot.ok("screenshot", json!({"save_to": path})).await;
    assert!(std::fs::metadata(&path).unwrap().len() > 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn every_row_shows_in_both_appearances() {
    for appearance in ["light", "dark"] {
        let pilot = Pilot::start().await;
        let data = data_dir(&pilot).await;
        let board = shapes(&["a", "b"]);
        let long = format!("{}.board", "a long name ".repeat(12).trim_end());
        put(&data, 'a', &long, 12, &board);
        put(&data, 'b', "newer.board", 40, &common::newer_board(&board));
        put(&data, 'c', "damaged.board", 90, "not a board\n");
        put(&data, 'd', "barred.board", 200, &board);
        // Its lock cannot be taken, for as long as a folder is in the lock file's place.
        std::fs::create_dir(data.join("recovery/dddddddddddddddd.lock")).unwrap();
        launch(&pilot, appearance).await;
        let shot = |row: &str| format!("recovery-{row}-{appearance}");

        let tree = shows(&pilot, "recovery-offer").await;
        let text = name(&tree, "recovery-offer");
        assert!(
            text.starts_with("Placemat closed before a long name"),
            "{text}"
        );
        let end = "This copy was made 12 minutes ago. 2 more after this one.";
        assert!(text.ends_with(end), "{text}");
        let all = ["recovery-restore", "recovery-discard", "recovery-later"];
        look(&pilot, "recovery-offer", &all, &shot("offer")).await;
        let tree = shows(&pilot, "recovery-unread").await;
        let text = name(&tree, "recovery-unread");
        assert!(text.contains("dddddddddddddddd.board"), "{text}");
        look(
            &pilot,
            "recovery-unread",
            &["recovery-unread-dismiss"],
            &shot("unread"),
        )
        .await;
        click(&pilot, "recovery-unread-dismiss").await;

        // Restored without its file, since its last line names none.
        let restored = data.join("recovery/aaaaaaaaaaaaaaaa.board");
        let before = inode(&restored);
        click(&pilot, "recovery-restore").await;
        shows(&pilot, "recovery-moved").await;
        title_is(&pilot, "*Untitled - Placemat").await;
        let tree = pilot.ok("tree", json!({})).await;
        let text = name(&tree, "recovery-offer");
        assert!(
            text.starts_with("A newer Placemat kept a copy of newer.board."),
            "{text}"
        );
        assert!(find_node(&tree, "recovery-restore").is_none(), "{tree}");
        look(
            &pilot,
            "recovery-offer",
            &["recovery-discard"],
            &shot("newer"),
        )
        .await;
        look(
            &pilot,
            "recovery-moved",
            &["recovery-moved-dismiss"],
            &shot("moved"),
        )
        .await;

        click(&pilot, "recovery-discard").await;
        let asked = pilot.ok("dialog", json!({})).await;
        assert_eq!(
            asked["dialog"]["message"],
            json!("Discard the recovery copy of newer.board?")
        );
        assert_eq!(asked["dialog"]["buttons"], json!(["Cancel", "Discard"]));
        pilot.ok("dialog", json!({"button": "Discard"})).await;
        for _ in 0..40 {
            let tree = pilot.ok("tree", json!({})).await;
            if name(&tree, "recovery-offer").contains("damaged.board") {
                break;
            }
            pilot.ok("wait", json!({"ms": 250})).await;
        }
        look(
            &pilot,
            "recovery-offer",
            &["recovery-discard"],
            &shot("damaged"),
        )
        .await;

        // The restored board is copied once more, and a copy makes the folder writable again.
        for _ in 0..40 {
            if inode(&restored) != before {
                break;
            }
            pilot.ok("wait", json!({"ms": 250})).await;
        }
        assert_ne!(
            inode(&restored),
            before,
            "no new copy of the restored board"
        );
        let recovery = data.join("recovery");
        let barred = common::read_only_dir(&recovery);
        click(&pilot, "recovery-discard").await;
        pilot.ok("dialog", json!({"button": "Discard"})).await;
        shows(&pilot, "recovery-stuck").await;
        look(
            &pilot,
            "recovery-stuck",
            &["recovery-stuck-dismiss"],
            &shot("stuck"),
        )
        .await;
        drop(barred);
        assert_eq!(copies(&data), 3, "only the discarded copy may go");
        pilot.ok("close", json!({})).await;
        pilot.assert_bus_untouched();
    }
}

// The narrowest window the app allows, with a name that can only break inside a word and a path
// that is wider than the row.
#[tokio::test(flavor = "multi_thread")]
async fn the_offers_fit_the_narrowest_window() {
    let narrowest = 480.0;
    for appearance in ["light", "dark"] {
        let pilot = Pilot::start().await;
        let data = data_dir(&pilot).await;
        let board = shapes(&["a", "b"]);
        let long = format!("Quarterly planning {}.board", "whiteboard_".repeat(9));
        put(&data, 'a', &long, 12, &board);
        put(&data, 'b', &long, 40, "not a board\n");
        launch_wide(&pilot, appearance, narrowest).await;
        shows(&pilot, "recovery-offer").await;
        let all = ["recovery-restore", "recovery-discard", "recovery-later"];
        let shot = format!("recovery-narrow-offer-{appearance}");
        look_wide(&pilot, narrowest, "recovery-offer", &all, &shot).await;

        // Put away, the first copy stays and the next one shows.
        click(&pilot, "recovery-later").await;
        let tree = pilot.ok("tree", json!({})).await;
        let text = name(&tree, "recovery-offer");
        assert!(text.contains("could not be read. It is kept at"), "{text}");
        let shot = format!("recovery-narrow-damaged-{appearance}");
        look_wide(&pilot, narrowest, "recovery-offer", &all[1..], &shot).await;
        click(&pilot, "recovery-later").await;
        let tree = pilot.ok("tree", json!({})).await;
        assert!(find_node(&tree, "recovery-offer").is_none(), "{tree}");
        assert_eq!(copies(&data), 2, "Later removed a copy");
        pilot.ok("close", json!({})).await;
        pilot.assert_bus_untouched();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restored_board_survives_another_kill_and_goes_with_its_save() {
    let pilot = Pilot::start().await;
    let data = data_dir(&pilot).await;
    let dir = tempfile::TempDir::new().unwrap();
    let mine = dir.path().join("mine.board");
    std::fs::write(&mine, shapes(&["a"])).unwrap();
    leave(&data, &shapes(&["a", "b"]), from_file(&mine));
    // Killed twice: with the offer unanswered, then with the board restored and not saved.
    for restored in [false, true] {
        let launched = launch(&pilot, "light").await;
        shows(&pilot, "recovery-offer").await;
        if restored {
            click(&pilot, "recovery-restore").await;
            title_is(&pilot, "*mine.board - Placemat").await;
            assert_eq!(leaves(&pilot.ok("tree", json!({})).await).len(), 2);
        }
        sigterm(&pilot, &launched).await;
        assert_eq!(copies(&data), 1, "restored: {restored}");
    }
    launch(&pilot, "light").await;
    shows(&pilot, "recovery-restore").await;
    click(&pilot, "recovery-restore").await;
    title_is(&pilot, "*mine.board - Placemat").await;
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    title_is(&pilot, "mine.board - Placemat").await;
    assert_eq!(std::fs::read_to_string(&mine).unwrap(), shapes(&["a", "b"]));
    for _ in 0..40 {
        if copies(&data) == 0 {
            break;
        }
        pilot.ok("wait", json!({"ms": 250})).await;
    }
    assert_eq!(copies(&data), 0, "the saved board's copy stayed");
    pilot.ok("close", json!({"keep_data": true})).await;
    launch(&pilot, "light").await;
    pilot.ok("wait", json!({"ms": 1000})).await;
    let tree = pilot.ok("tree", json!({})).await;
    assert!(find_node(&tree, "recovery-offer").is_none(), "{tree}");
}

// The first restore changes the original by saving over it, so the second copy no longer fits.
#[tokio::test(flavor = "multi_thread")]
async fn two_copies_of_one_file_never_overwrite_each_other() {
    let pilot = Pilot::start().await;
    let data = data_dir(&pilot).await;
    let dir = tempfile::TempDir::new().unwrap();
    let mine = dir.path().join("mine.board");
    std::fs::write(&mine, shapes(&["a"])).unwrap();
    leave(&data, &shapes(&["a", "b"]), from_file(&mine));
    leave(&data, &shapes(&["a", "b", "c"]), from_file(&mine));
    launch(&pilot, "light").await;
    shows(&pilot, "recovery-restore").await;
    click(&pilot, "recovery-restore").await;
    title_is(&pilot, "*mine.board - Placemat").await;
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    title_is(&pilot, "mine.board - Placemat").await;
    let saved = std::fs::read_to_string(&mine).unwrap();
    assert_ne!(saved, shapes(&["a"]));
    click(&pilot, "recovery-restore").await;
    title_is(&pilot, "*Untitled - Placemat").await;
    shows(&pilot, "recovery-moved").await;
    assert_eq!(std::fs::read_to_string(&mine).unwrap(), saved);
}

/// The tree once the element `id` is there. Polled, since a session's tree cannot wait.
async fn polled(pilot: &Pilot, id: &str) -> Value {
    let mut tree = Value::Null;
    for _ in 0..40 {
        tree = pilot.ok("tree", json!({})).await;
        if find_node(&tree, id).is_some() {
            return tree;
        }
        pilot.ok("wait", json!({"ms": 250})).await;
    }
    panic!("{id} never showed: {tree}");
}

/// Draws a box in the middle of the window's lower half.
async fn draw_box(pilot: &Pilot) {
    pilot.ok("key", json!({"keys": "r"})).await;
    let (from, to) = (
        json!({"x": 500.0, "y": 500.0}),
        json!({"x": 640.0, "y": 600.0}),
    );
    pilot.ok("drag", json!({"from": from, "to": to})).await;
}

/// Lets a turn and a write pass, with room for a slow machine, then ends the app `launched` with
/// SIGTERM as a session manager does. Closing it through the pilot would ask it to quit.
async fn sigterm(pilot: &Pilot, launched: &Value) {
    pilot.ok("wait", json!({"ms": 5000})).await;
    let pid = launched["host_pid"].as_u64().unwrap().to_string();
    let sent = std::process::Command::new("kill")
        .args(["-TERM", &pid])
        .status()
        .unwrap();
    assert!(sent.success(), "kill -TERM failed");
    // Gone, or a zombie until the pilot reaps it.
    let stat = format!("/proc/{pid}/stat");
    for _ in 0..200 {
        if std::fs::read_to_string(&stat).map_or(true, |stat| stat.contains(") Z ")) {
            pilot.ok("close", json!({"keep_data": true})).await;
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the app outlived a SIGTERM");
}

// Nothing here leaves a copy but the app's own timer.
#[tokio::test(flavor = "multi_thread")]
async fn an_edit_survives_a_sigterm() {
    let pilot = Pilot::start().await;
    let dir = tempfile::TempDir::new().unwrap();
    let mine = dir.path().join("mine.board");
    std::fs::write(&mine, shapes(&["a"])).unwrap();
    let launched = pilot
        .ok("launch", common::launch_with("headless", &[&mine]))
        .await;
    polled(&pilot, "tool-rect").await;
    draw_box(&pilot).await;
    title_is(&pilot, "*mine.board - Placemat").await;
    sigterm(&pilot, &launched).await;
    assert_eq!(std::fs::read_to_string(&mine).unwrap(), shapes(&["a"]));

    launch(&pilot, "light").await;
    let tree = polled(&pilot, "recovery-offer").await;
    let text = name(&tree, "recovery-offer");
    assert!(
        text.starts_with("Placemat closed before mine.board was saved."),
        "{text}"
    );
    click(&pilot, "recovery-restore").await;
    title_is(&pilot, "*mine.board - Placemat").await;
    pilot.ok("key", json!({"keys": "ctrl-s"})).await;
    title_is(&pilot, "mine.board - Placemat").await;
    let saved = load(&std::fs::read(&mine).unwrap()).unwrap().board;
    assert_eq!(saved.len(), 2, "the edit is missing");
}

// The installed app's own start, with the folder it takes from the environment. A new board,
// since the sandbox shows a later launch none of the files of the first.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a session window; runs in the local make pilot-check"]
async fn an_edit_survives_a_sigterm_in_a_session() {
    let pilot = Pilot::start().await;
    let launched = pilot.ok("launch", launch_args("session")).await;
    polled(&pilot, "open-board").await;
    pilot.ok("key", json!({"keys": "ctrl-n"})).await;
    // The tools have no ids in a session.
    polled(&pilot, "board-canvas").await;
    draw_box(&pilot).await;
    sigterm(&pilot, &launched).await;

    let mut args = launch_args("session");
    args["keep_data"] = json!(true);
    pilot.ok("launch", args).await;
    let tree = polled(&pilot, "recovery-offer").await;
    let text = name(&tree, "recovery-offer");
    assert!(
        text.starts_with("Placemat closed before an untitled board was saved."),
        "{text}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copy_that_cannot_be_kept_is_said_in_both_appearances() {
    for appearance in ["light", "dark"] {
        let pilot = Pilot::start().await;
        let data = data_dir(&pilot).await;
        std::fs::write(data.join("recovery"), "in its place").unwrap();
        launch(&pilot, appearance).await;
        // What the look says of the same folder comes first, so that it does not move the rows.
        shows(&pilot, "recovery-unread").await;
        click(&pilot, "recovery-unread-dismiss").await;
        pilot.ok("key", json!({"keys": "ctrl-n"})).await;
        draw_box(&pilot).await;
        let tree = shows(&pilot, "recovery-error").await;
        let text = name(&tree, "recovery-error");
        assert!(
            text.starts_with("Placemat cannot keep recovery copies: "),
            "{text}"
        );
        let shot = format!("recovery-error-{appearance}");
        look(&pilot, "recovery-error", &["recovery-error-dismiss"], &shot).await;
        click(&pilot, "recovery-error-dismiss").await;
        let tree = pilot.ok("tree", json!({})).await;
        assert!(find_node(&tree, "recovery-error").is_none(), "{tree}");
        pilot.ok("close", json!({})).await;
        pilot.assert_bus_untouched();
    }
}
