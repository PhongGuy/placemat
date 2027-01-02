//! How the headless app starts, quits and ends at a panic on each system, without our hook.

use std::path::Path;
use std::time::Duration;

use gpui_kit::{App, AppContext as _, Application, AsyncApp};

use crate::child::{Ended, note, play};

/// What std says, where it can, before it aborts because a panic reached a function that cannot
/// unwind.
const CANNOT_UNWIND: &str = "panic: panic in a function that cannot unwind";

/// Runs the headless app, and `act` in a task on its main thread once it is up, which is where
/// the app's own work runs.
pub fn app(
    dir: &Path,
    setup: impl FnOnce(&mut App) + 'static,
    act: impl AsyncFnOnce(&mut AsyncApp) + 'static,
) {
    run(gpui_kit::platform::headless(), dir, setup, act);
}

/// [`app`] in `app`, which may show windows.
pub fn run(
    app: Application,
    dir: &Path,
    setup: impl FnOnce(&mut App) + 'static,
    act: impl AsyncFnOnce(&mut AsyncApp) + 'static,
) {
    let dir = dir.to_path_buf();
    app.run(move |cx| {
        setup(cx);
        note(&dir, "started");
        cx.spawn(async move |cx| act(cx).await).detach();
    });
}

/// Notes each panic's text, as the hook will see it.
pub fn note_panics(dir: &Path) {
    let (dir, previous) = (dir.to_path_buf(), std::panic::take_hook());
    std::panic::set_hook(Box::new(move |info| {
        let text = info.payload_as_str().unwrap_or("no text");
        note(&dir, &format!("panic: {text}"));
        previous(info);
    }));
}

pub fn quits(dir: &Path) {
    let at = dir.to_path_buf();
    app(
        dir,
        |_| {},
        async move |cx| {
            let seven = cx.background_spawn(async { 7 }).await;
            note(&at, &format!("the job gave {seven}"));
            let timer = cx.background_executor().timer(Duration::from_millis(20));
            timer.await;
            note(&at, "quitting");
            cx.update(|cx| cx.quit());
        },
    );
}

pub fn main_panics(dir: &Path) {
    note_panics(dir);
    app(dir, |_| {}, async |_| panic!("in a task"));
}

pub fn job_panics(dir: &Path) {
    note_panics(dir);
    app(
        dir,
        |_| {},
        async |cx| cx.background_spawn(async { panic!("in a job") }).await,
    );
}

pub fn the_headless_app_starts_and_quits_by_itself() {
    let ended = play("start::quits");
    assert!(ended.status.success(), "{}", ended.status);
    let wanted = ["started", "the job gave 7", "quitting"];
    // On macOS the quit ends the process inside the run loop, so nothing notes a return.
    assert_eq!(ended.notes[..3], wanted, "not every step");
}

/// Fails unless the one panic `text` ended the app by a fault and not by unwinding to `main`. Std
/// may add that it cannot unwind: that depends on how GPUI's callbacks were compiled, so nothing
/// may count on it.
fn aborted(ended: &Ended, text: &str) {
    assert!(ended.notes.len() >= 2, "{:?}", ended.notes);
    assert_eq!(ended.notes[..2], ["started", text], "other panics");
    let rest = &ended.notes[2..];
    assert!(rest.is_empty() || rest == [CANNOT_UNWIND], "{rest:?}");
    assert!(!ended.status.success(), "{}", ended.status);
    assert_ne!(ended.status.code(), Some(101), "it unwound to the end");
}

pub fn a_main_thread_panic_ends_the_app() {
    let ended = play("start::main_panics");
    if cfg!(target_os = "linux") {
        let want = ["started", "panic: in a task"];
        assert_eq!(ended.notes, want, "other panics");
        assert_eq!(ended.status.code(), Some(101), "{}", ended.status);
    } else {
        aborted(&ended, "panic: in a task");
    }
}

pub fn an_awaited_jobs_panic_ends_the_app() {
    let ended = play("start::job_panics");
    if cfg!(target_os = "linux") {
        // The job's own panic, then that of the task that waited for it.
        assert_eq!(ended.notes.len(), 3, "{:?}", ended.notes);
        let want = ["started", "panic: in a job"];
        assert_eq!(ended.notes[..2], want, "other panics");
        assert_ne!(ended.notes[2], CANNOT_UNWIND, "std aborted it");
        assert_eq!(ended.status.code(), Some(101), "{}", ended.status);
    } else {
        aborted(&ended, "panic: in a job");
    }
}
