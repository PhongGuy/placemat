//! What an earlier run left behind: a data dir that outlives a launch, a recovery copy or a
//! crash report in it, and the rows that offer them.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use placemat_core::crash::{Place, Report, Thread, write};
use serde_json::{Value, json};

use super::{Pilot, find_node, launch_args, node, rect};

/// Starts the app once, so that there is a data dir to leave copies in, and closes it again.
/// Returns that dir, canonical, as the app's own paths are.
pub async fn data_dir(pilot: &Pilot) -> PathBuf {
    pilot.ok("launch", launch_args("headless")).await;
    let closed = pilot.ok("close", json!({"keep_data": true})).await;
    std::fs::canonicalize(closed["data_dir"].as_str().unwrap()).unwrap()
}

/// Launches in `appearance`, `width` wide, on the kept data dir, and gives what the pilot says.
pub async fn launch_wide(pilot: &Pilot, appearance: &str, width: f64) -> Value {
    let mut args = launch_args("headless");
    args["width"] = json!(width);
    args["keep_data"] = json!(true);
    args["appearance"] = json!(appearance);
    pilot.ok("launch", args).await
}

/// Writes the copy `digit` with a last line naming `name`, as made `minutes` ago.
pub fn put(data: &Path, digit: char, name: &str, minutes: u64, text: &str) -> PathBuf {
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

/// The longest report a release build writes, or nearly so.
pub fn report() -> Report {
    let job = Place::new("crates/placemat-core/src/board/load.rs", 210, 9);
    let task = "/cargo/registry/async-task-4.8.0/src/task.rs";
    Report::new(Thread::Main, Some(Place::new(task, 463, 61))).with_earlier(
        Thread::Background,
        job,
        Duration::from_millis(3),
    )
}

/// Leaves [`report`] in `folder` as a Placemat that crashed a minute ago.
pub fn leave_report(folder: &Path) {
    drop(write(folder, &report()).unwrap());
    let [file] = std::fs::read_dir(folder)
        .unwrap()
        .collect::<Vec<_>>()
        .try_into()
        .unwrap();
    let file = std::fs::File::options()
        .write(true)
        .open(file.unwrap().path())
        .unwrap();
    let at = SystemTime::now() - Duration::from_secs(60);
    file.set_modified(at).unwrap();
}

/// The tree once the row `id` is there.
pub async fn shows(pilot: &Pilot, id: &str) -> Value {
    pilot
        .ok(
            "tree",
            json!({"wait_for": {"id": [id]}, "timeout_ms": 10_000}),
        )
        .await
}

pub async fn click(pilot: &Pilot, id: &str) {
    pilot.ok("click", json!({"target": {"id": [id]}})).await;
}

pub fn name<'a>(tree: &'a Value, id: &str) -> &'a str {
    node(tree, id)["name"].as_str().unwrap()
}

/// Saves a screenshot for a person to look at, and checks that the row `id` lies in the window,
/// `width` wide, with its buttons inside it.
pub async fn look_wide(pilot: &Pilot, width: f64, id: &str, buttons: &[&str], shot: &str) {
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

/// The tree once the element `id` is there. Polled, since a session's tree cannot wait.
pub async fn polled(pilot: &Pilot, id: &str) -> Value {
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
