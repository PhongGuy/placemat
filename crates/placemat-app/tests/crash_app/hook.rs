//! What the real hook does at a panic in the running app.

use std::panic::catch_unwind;
use std::path::Path;
use std::time::{Duration, Instant};

use gpui_kit::{App, AppContext as _, AsyncApp};
use placemat_app::crash::hook::install;
use placemat_core::crash::{self, latest};
use placemat_core::writes::InFlight;

use crate::child::{Ended, crashing, note, play};
use crate::start::{app, note_panics, run};
use crate::window::{self, Fault};

/// Where the children's reports go, in their folder.
pub const CRASHES: &str = "state/crashes";

/// This file, as a report names it.
const HERE: &str = "crates/placemat-app/tests/crash_app/hook.rs:";

/// The longest a panic waits for writes.
pub const WAIT: Duration = Duration::from_millis(1_800);

/// Runs the headless app under the real hook, as the app's own `main` is to do.
pub fn hooked(
    dir: &Path,
    setup: impl FnOnce(&mut App) + 'static,
    act: impl AsyncFnOnce(&mut AsyncApp) + 'static,
) {
    install(Some(dir.join(CRASHES)));
    app(dir, setup, act);
}

/// Starts a write that lands in 300 ms.
pub fn start_write(dir: &Path) {
    let (dir, write) = (dir.to_path_buf(), InFlight::start());
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        note(&dir, "landed");
        drop(write);
    });
}

/// Holds a write for 1.5 s, so that a helper slower than its answer may be still has the report in
/// place before the end.
fn hold_write() {
    let write = InFlight::start();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(1_500));
        drop(write);
    });
}

/// The names in the crash folder of the child whose folder is `dir`.
pub fn files(dir: &Path) -> Vec<String> {
    let Ok(files) = std::fs::read_dir(dir.join(CRASHES)) else {
        return Vec::new();
    };
    files
        .map(|file| file.unwrap().file_name().into_string().unwrap())
        .collect()
}

impl Ended {
    /// Fails unless the child ended as a failure. Each system has its own status for that.
    pub fn crashed(&self) {
        assert!(!self.status.success(), "{}", self.status);
        assert!(!self.noted("returned"), "it went on");
    }

    /// Fails unless the write from [`start_write`] was done before the end.
    pub fn landed(&self) {
        assert!(self.noted("landed"), "the write was cut: {:?}", self.notes);
    }

    /// Fails if it used up the whole wait. Says nothing on Windows, whose error reporting may hold
    /// a process that aborted.
    pub fn ended_early(&self) {
        let took = self.took.unwrap();
        assert!(cfg!(windows) || took < WAIT, "{took:?}");
    }

    /// The text of the one report it left.
    pub fn report(&self) -> String {
        self.newest_report(1)
    }

    /// The text of the newest report it left. Fails if there are over `most`, or anything else. Two
    /// are right where one panic follows another: the end may come before the older one is removed.
    pub fn newest_report(&self, most: usize) -> String {
        let left = files(self.dir());
        let reports = left.iter().all(|name| name.ends_with(".json"));
        assert!(reports && (1..=most).contains(&left.len()), "{left:?}");
        let kept = latest(&self.dir().join(CRASHES)).unwrap();
        kept.expect("a readable report").report().text()
    }
}

/// The line of `report` that starts with `name`, without that.
pub fn line<'a>(report: &'a str, name: &str) -> Option<&'a str> {
    report.lines().find_map(|line| line.strip_prefix(name))
}

pub fn caught(dir: &Path) {
    let at = dir.to_path_buf();
    hooked(
        dir,
        |_| {},
        async move |cx| {
            let (write, start) = (InFlight::start(), Instant::now());
            assert!(crash::caught(|| panic!("caught")).is_err(), "no panic");
            note(&at, &format!("waited: {}", start.elapsed() >= WAIT));
            drop(write);
            note(&at, &format!("files: {}", files(&at).len()));
            cx.update(|cx| cx.quit());
        },
    );
}

pub fn a_panic_that_core_catches_costs_no_report_and_no_wait() {
    let ended = play("hook::caught");
    assert!(ended.status.success(), "{}", ended.status);
    assert!(ended.noted("waited: false"), "{:?}", ended.notes);
    assert!(ended.noted("files: 0"), "{:?}", ended.notes);
}

pub fn main_crash(dir: &Path) {
    let at = dir.to_path_buf();
    hooked(
        dir,
        |_| {},
        async move |_| {
            start_write(&at);
            crashing(&at);
            panic!("in a task");
        },
    );
}

pub fn a_main_thread_crash_is_reported_and_waits_for_the_writes() {
    let ended = play("hook::main_crash");
    ended.crashed();
    ended.landed();
    ended.ended_early();
    let report = ended.report();
    let place = line(&report, "Where: ").unwrap();
    assert!(place.starts_with(HERE), "{report}");
    assert!(place.ends_with(" (main thread)"), "{report}");
    assert_eq!(line(&report, "Shortly before: "), None, "{report}");
}

pub fn job_crash(dir: &Path) {
    let at = dir.to_path_buf();
    hooked(
        dir,
        |_| {},
        async move |cx| {
            start_write(&at);
            crashing(&at);
            cx.background_spawn(async { panic!("in a job") }).await
        },
    );
}

// On Linux the job's worker ends alone, and the task that waits for it then ends the app at a place
// that says nothing. Elsewhere the job itself ends the app.
pub fn an_awaited_jobs_crash_is_reported_and_named() {
    let ended = play("hook::job_crash");
    ended.crashed();
    ended.landed();
    // The second panic on Linux may end the process before the first one's report is removed.
    let report = ended.newest_report(if cfg!(target_os = "linux") { 2 } else { 1 });
    let (name, thread) = if cfg!(target_os = "linux") {
        let place = line(&report, "Where: ").unwrap();
        assert!(place.ends_with(" (main thread)"), "{report}");
        ("Shortly before: ", " (background thread, ")
    } else {
        ("Where: ", " (background thread)")
    };
    let job = line(&report, name).unwrap();
    assert!(job.starts_with(HERE) && job.contains(thread), "{report}");
}

/// Panics where nothing can unwind, so std says its abort text after the panic.
pub extern "C" fn panic_in_c() {
    panic!("in a callback");
}

pub fn cannot_unwind(dir: &Path) {
    hooked(
        dir,
        |_| {},
        async |cx| {
            hold_write();
            std::thread::spawn(panic_in_c);
            // The app lives on meanwhile, and is ended by that thread.
            let timer = cx.background_executor().timer(Duration::from_secs(30));
            timer.await;
        },
    );
}

pub fn a_crash_names_the_panic_and_not_stds_own_line() {
    let ended = play("hook::cannot_unwind");
    ended.crashed();
    let report = ended.report();
    let place = line(&report, "Where: ").unwrap();
    assert!(place.starts_with(HERE), "{report}");
    assert!(place.ends_with(" (background thread)"), "{report}");
    assert_eq!(line(&report, "Shortly before: "), None, "{report}");
}

/// Panics in a catch that is not marked, and notes the crash folder's files once a report is there,
/// since a slow helper may still be writing it.
fn survive(dir: &Path) {
    assert!(catch_unwind(|| panic!("caught")).is_err(), "no panic");
    let start = Instant::now();
    while !files(dir).iter().any(|name| name.ends_with(".json")) {
        assert!(start.elapsed() < Duration::from_secs(20), "no report");
        std::thread::sleep(Duration::from_millis(5));
    }
    note(dir, &format!("after it: {}", files(dir).len()));
}

pub fn survived(dir: &Path) {
    let at = dir.to_path_buf();
    hooked(
        dir,
        |_| {},
        async move |cx| {
            survive(&at);
            let timer = cx.background_executor().timer(Duration::from_secs(8));
            timer.await;
            note(&at, &format!("later: {}", files(&at).len()));
            cx.update(|cx| cx.quit());
        },
    );
}

pub fn a_report_is_taken_back_when_the_app_lives_on() {
    let ended = play("hook::survived");
    assert!(ended.status.success(), "{}", ended.status);
    assert!(ended.noted("after it: 1"), "{:?}", ended.notes);
    assert!(ended.noted("later: 0"), "{:?}", ended.notes);
}

/// Survives a panic whose report cannot be removed when it is due, and can be soon after.
#[cfg(unix)]
pub fn survived_while_stuck(dir: &Path) {
    use std::fs::{Permissions, set_permissions};
    use std::os::unix::fs::PermissionsExt as _;

    let at = dir.to_path_buf();
    hooked(
        dir,
        |_| {},
        async move |cx| {
            survive(&at);
            let folder = at.join(CRASHES);
            set_permissions(&folder, Permissions::from_mode(0o500)).unwrap();
            let timer = cx.background_executor().timer(Duration::from_millis(7_500));
            timer.await;
            note(&at, &format!("stuck: {}", files(&at).len()));
            set_permissions(&folder, Permissions::from_mode(0o700)).unwrap();
            let timer = cx.background_executor().timer(Duration::from_secs(4));
            timer.await;
            note(&at, &format!("later: {}", files(&at).len()));
            cx.update(|cx| cx.quit());
        },
    );
}

#[cfg(unix)]
pub fn a_report_that_cannot_be_removed_at_first_is_taken_back_soon_after() {
    let ended = play("hook::survived_while_stuck");
    assert!(ended.status.success(), "{}", ended.status);
    assert!(
        ended.noted("stuck: 1"),
        "{:?} (running as root defeats this test)",
        ended.notes
    );
    assert!(ended.noted("later: 0"), "{:?}", ended.notes);
}

pub fn survived_and_quit(dir: &Path) {
    let at = dir.to_path_buf();
    install(Some(dir.join(CRASHES)));
    // Without a window system, macOS ends the app and never tells its quit hook.
    let app = if cfg!(target_os = "macos") {
        gpui_kit::application()
    } else {
        gpui_kit::platform::headless()
    };
    run(app, dir, placemat_app::app::on_quit, async move |cx| {
        survive(&at);
        cx.update(|cx| cx.quit());
    });
}

pub fn a_quit_right_after_a_survived_panic_takes_its_report_back() {
    let ended = play("hook::survived_and_quit");
    assert!(ended.status.success(), "{}", ended.status);
    assert!(ended.noted("after it: 1"), "{:?}", ended.notes);
    let left = files(ended.dir());
    assert!(left.is_empty(), "{left:?}");
}

pub fn six_and_a_crash(dir: &Path) {
    let at = dir.to_path_buf();
    hooked(
        dir,
        |_| {},
        async move |cx| {
            let mut seen = Vec::new();
            for which in 1..=6 {
                if which == 6 {
                    start_write(&at);
                }
                survive(&at);
                seen.push(files(&at));
            }
            // Every report has a name of its own, so the same one means that none was written.
            let new: Vec<bool> = seen.windows(2).map(|pair| pair[0] != pair[1]).collect();
            note(&at, &format!("new: {new:?}"));
            std::thread::spawn(panic_in_c);
            let timer = cx.background_executor().timer(Duration::from_secs(30));
            timer.await;
        },
    );
}

// The seventh panic is not written either, until std says that it ends the app.
pub fn the_sixth_panic_in_a_row_is_written_only_if_it_is_a_crash() {
    let ended = play("hook::six_and_a_crash");
    let one_each = ended.notes.iter().filter(|note| *note == "after it: 1");
    assert_eq!(one_each.count(), 6, "{:?}", ended.notes);
    // The sixth waits for a write all the same, as it may be the end of the app.
    let landed = ended.notes.iter().position(|note| note == "landed");
    let sixth = ended.notes.iter().rposition(|note| note == "after it: 1");
    assert!(landed.is_some() && landed < sixth, "{:?}", ended.notes);
    assert!(
        ended.noted("new: [true, true, true, true, false]"),
        "{:?}",
        ended.notes
    );
    ended.crashed();
    // The abort may end the process before the report of the fifth is removed.
    let report = ended.newest_report(2);
    let place = line(&report, "Where: ").unwrap();
    assert!(place.starts_with(HERE), "{report}");
    assert!(place.ends_with(" (background thread)"), "{report}");
    let before = line(&report, "Shortly before: ").unwrap();
    assert!(before.contains(" (main thread, "), "{report}");
}

/// Runs the app with a window under the real hook, whose previous hook notes each panic.
fn hooked_window(dir: &Path, fault: Fault) {
    note_panics(dir);
    install(Some(dir.join(CRASHES)));
    window::panics(dir, fault);
}

pub fn drawing(dir: &Path) {
    hooked_window(dir, Fault::Drawing);
}

pub fn event(dir: &Path) {
    hooked_window(dir, Fault::Event);
}

// Right whichever way the system takes the panic: see the line of each child.
pub fn a_crash_in_a_window_leaves_a_report_and_a_survived_one_none() {
    for (scene, text) in [
        ("hook::drawing", "in drawing"),
        ("hook::event", "in an event"),
    ] {
        let Some(ended) = window::seen(scene, text) else {
            continue;
        };
        if ended.noted("lived on") {
            let left = files(ended.dir());
            assert!(left.is_empty(), "{scene}: {left:?}");
            continue;
        }
        ended.crashed();
        let report = ended.report();
        let place = line(&report, "Where: ").unwrap();
        assert!(place.contains("/tests/crash_app/window.rs:"), "{report}");
        assert!(place.ends_with(" (main thread)"), "{report}");
    }
}
