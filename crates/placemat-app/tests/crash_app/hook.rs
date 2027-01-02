//! What the real hook does at a panic in the running app.

use std::path::Path;
use std::time::{Duration, Instant};

use gpui_kit::{App, AppContext as _, AsyncApp};
use placemat_app::crash::hook::install;
use placemat_core::crash::{self, latest};
use placemat_core::writes::InFlight;

use crate::child::{Ended, crashing, note, play};
use crate::start::app;

/// Where the children's reports go, in their folder.
pub const CRASHES: &str = "state/crashes";

/// This file, as a report names it.
pub const HERE: &str = "crates/placemat-app/tests/crash_app/hook.rs:";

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

    /// The text of the newest report it left. Fails if there are over `most`, or anything else.
    fn newest_report(&self, most: usize) -> String {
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
