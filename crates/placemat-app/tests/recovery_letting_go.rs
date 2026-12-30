//! When the copy of a restored board goes: once the work is saved or given up, and never before.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::{TestAppContext, VisualTestContext};
use placemat_app::updates::{self, Launcher, OtherWindows, QuitBy, Windows, quit_by};
use placemat_core::board::write;
use placemat_core::update::Claim;

use crate::recovery_util::{
    boxes, click, copies, free_names, from_file, leave, leave_at, pass, put, shapes, shown, title,
    until, window,
};
use crate::update_at_quit::ready_to_restart;

/// `mine.board` with one box in `dir`, restored from a copy with two that is still there.
pub fn restored(cx: &mut TestAppContext, dir: &Path) -> (VisualTestContext, PathBuf, PathBuf) {
    let file = dir.join("mine.board");
    put(&file, &write(&boxes(1)).unwrap());
    let folder = dir.join("recovery");
    let copy = leave(&folder, boxes(2), from_file(&file));
    let mut window = window(cx, &folder, None);
    click(&mut window, "recovery-restore");
    assert_eq!(title(&mut window), "*mine.board - Placemat", "not restored");
    (window, file, copy)
}

/// Waits until neither the copy nor its lock file is there.
pub fn gone(copy: &Path) {
    until("the copy goes", || {
        !copy.exists() && !copy.with_extension("lock").exists()
    });
}

/// Gives a removal that should not happen the time to.
fn stays(copy: &Path) {
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(shapes(copy), 2, "the copy changed");
}

#[gpui_kit::test]
fn a_save_lets_go_of_the_copy(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (mut window, file, copy) = restored(cx, dir.path());
    window.simulate_keystrokes("secondary-s");
    assert_eq!(title(&mut window), "mine.board - Placemat");
    assert_eq!(shapes(&file), 2);
    gone(&copy);
}

#[gpui_kit::test]
fn a_save_that_fails_or_is_refused_keeps_the_copy(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (mut window, file, copy) = restored(cx, dir.path());
    window.simulate_keystrokes("secondary-shift-s");
    let missing = dir.path().join("missing/x.board");
    cx.simulate_new_path_selection(|_| Some(missing));
    cx.run_until_parked();
    assert!(shown(&mut window, "board-save-error").is_some());
    stays(&copy);
    put(&file, &write(&boxes(3)).unwrap());
    window.simulate_keystrokes("secondary-s");
    window.run_until_parked();
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    stays(&copy);
}

#[gpui_kit::test]
fn dont_save_lets_go_and_cancel_does_not(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (mut window, file, copy) = restored(cx, dir.path());
    window.simulate_keystrokes("secondary-n");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    stays(&copy);
    window.simulate_keystrokes("secondary-n");
    cx.simulate_prompt_answer("Don't Save");
    assert_eq!(title(&mut window), "Untitled - Placemat");
    gone(&copy);
    assert_eq!(shapes(&file), 1);
}

#[gpui_kit::test]
fn closing_the_window_with_dont_save_lets_go(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (mut window, _, copy) = restored(cx, dir.path());
    assert!(!window.simulate_close());
    window.run_until_parked();
    cx.simulate_prompt_answer("Don't Save");
    cx.run_until_parked();
    gone(&copy);
}

#[gpui_kit::test]
fn reloading_a_file_that_changed_lets_go_and_keeping_does_not(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (mut window, file, copy) = restored(cx, dir.path());
    for (n, answer) in [(3, "Keep my changes"), (4, "Reload")] {
        put(&file, &write(&boxes(n)).unwrap());
        pass(&window, Duration::from_secs(3));
        stays(&copy);
        cx.simulate_prompt_answer(answer);
        cx.run_until_parked();
    }
    assert_eq!(title(&mut window), "mine.board - Placemat");
    gone(&copy);
}

#[gpui_kit::test]
fn a_reload_that_fails_keeps_the_copy(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (mut window, file, copy) = restored(cx, dir.path());
    put(&file, "not a board");
    pass(&window, Duration::from_secs(3));
    cx.simulate_prompt_answer("Reload");
    cx.run_until_parked();
    assert!(shown(&mut window, "board-reload-error").is_some());
    assert_eq!(title(&mut window), "*mine.board - Placemat");
    stays(&copy);
}

// The system ends the app without asking, as when the session ends.
#[gpui_kit::test]
fn an_end_nobody_chose_keeps_every_copy(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("recovery");
    let waiting = leave_at(&folder, 'a', "waiting.board", 1);
    let (_window, _, copy) = restored(cx, dir.path());
    cx.quit();
    stays(&copy);
    assert!(waiting.is_file());
    // This process goes on, so its keeper must be dropped before the locks are free.
    cx.update(|cx| placemat_app::recovery::init_in(cx, None));
    until("both are free again", || free_names(&folder).len() == 2);
}

// A folder that refuses removals, so only a try after the mode is back can succeed.
#[cfg(unix)]
mod refused {
    use super::*;
    use crate::recovery_by_hand::settle;
    use crate::recovery_util::{label, mode};

    #[gpui_kit::test]
    fn a_removal_that_fails_is_said_and_tried_again(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (mut window, _, copy) = restored(cx, dir.path());
        let folder = copy.parent().unwrap().to_path_buf();
        mode(&folder, 0o500);
        window.simulate_keystrokes("secondary-s");
        window.run_until_parked();
        until("the note shows", || {
            pass(&window, Duration::from_secs(2));
            shown(&mut window, "recovery-stuck").is_some()
        });
        let text = label(&mut window, "recovery-stuck");
        assert!(
            text.starts_with("The recovery copy of mine.board could not be removed: "),
            "{text}"
        );
        click(&mut window, "recovery-stuck-dismiss");
        pass(&window, Duration::from_secs(5));
        assert!(shown(&mut window, "recovery-stuck").is_none(), "said again");
        mode(&folder, 0o700);
        pass(&window, Duration::from_secs(2));
        gone(&copy);
    }

    #[gpui_kit::test]
    fn the_quit_tries_once_more_and_waits_for_it(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (mut window, _, copy) = restored(cx, dir.path());
        let folder = copy.parent().unwrap().to_path_buf();
        mode(&folder, 0o500);
        window.simulate_keystrokes("secondary-q");
        cx.simulate_prompt_answer("Don't Save");
        cx.run_until_parked();
        assert_eq!(cx.read(quit_by), QuitBy::App);
        stays(&copy);
        mode(&folder, 0o700);
        cx.quit();
        assert_eq!(copies(&folder), [] as [PathBuf; 0]);
    }

    // The setup may start the next Placemat, which would offer a copy that is still there.
    #[gpui_kit::test]
    fn the_quit_removes_the_copy_before_the_update_installs(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("recovery");
        let launcher = Arc::new(SeesCopies::of(&folder));
        let setup = Arc::<SeesCopies>::clone(&launcher);
        let _claim = updater(cx, dir.path(), usize::MAX, setup);
        let (mut window, _, copy) = restored(cx, dir.path());
        // The copy is still there when the quit begins, so only the quit's own try removes it.
        mode(&folder, 0o500);
        click(&mut window, "update-restart");
        cx.simulate_prompt_answer("Don't Save");
        cx.run_until_parked();
        settle(cx);
        stays(&copy);
        mode(&folder, 0o700);
        cx.quit();
        assert_eq!(*launcher.seen.lock().unwrap(), [Vec::<PathBuf>::new()]);
    }
}

// A folder that cannot be opened can still be written into, but not synced.
#[cfg(unix)]
pub mod unconfirmed {
    use super::*;
    use crate::recovery_util::mode;

    /// Saves `mine.board` in `dir`, which the system does not confirm.
    pub fn save(window: &mut VisualTestContext, dir: &Path) {
        mode(dir, 0o300);
        window.simulate_keystrokes("secondary-s");
        let title = title(window);
        mode(dir, 0o700);
        assert_eq!(title, "mine.board - Placemat", "not saved");
        assert!(
            shown(window, "board-save-warning").is_some(),
            "(root defeats this test)"
        );
    }

    /// The board restored in `dir` and saved to its file, which the system did not confirm.
    pub fn saved(cx: &mut TestAppContext, dir: &Path) -> (VisualTestContext, PathBuf) {
        let (mut window, file, copy) = restored(cx, dir);
        save(&mut window, dir);
        assert_eq!(shapes(&file), 2, "not written");
        stays(&copy);
        (window, copy)
    }

    #[gpui_kit::test]
    fn the_copy_outlives_the_save_and_goes_when_the_window_closes(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (mut window, copy) = saved(cx, dir.path());
        assert!(window.simulate_close(), "asked about a saved board");
        gone(&copy);
    }

    #[gpui_kit::test]
    fn the_copy_goes_with_the_next_confirmed_save(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (mut window, copy) = saved(cx, dir.path());
        window.simulate_keystrokes("secondary-shift-s");
        let path = dir.path().join("other.board");
        cx.simulate_new_path_selection(|_| Some(path));
        assert_eq!(title(&mut window), "other.board - Placemat");
        gone(&copy);
    }

    /// Presses `keys` after a save that was not confirmed, which lets go of the copy.
    fn goes_after(cx: &mut TestAppContext, keys: &str) {
        let dir = tempfile::tempdir().unwrap();
        let (mut window, copy) = saved(cx, dir.path());
        window.simulate_keystrokes(keys);
        window.run_until_parked();
        assert!(!cx.has_pending_prompt(), "asked about a saved board");
        gone(&copy);
    }

    #[gpui_kit::test]
    fn the_copy_goes_when_another_board_follows(cx: &mut TestAppContext) {
        goes_after(cx, "secondary-n");
    }

    #[gpui_kit::test]
    fn the_copy_goes_when_a_quit_follows(cx: &mut TestAppContext) {
        goes_after(cx, "secondary-q");
    }

    // The system ends the app without asking, and may lose power next.
    #[gpui_kit::test]
    fn the_copy_outlives_an_end_nobody_chose(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (_window, copy) = saved(cx, dir.path());
        cx.quit();
        stays(&copy);
    }
}

/// Finds another window open from the look numbered `from` on.
struct OpensLater {
    looks: AtomicUsize,
    from: usize,
}

impl Windows for OpensLater {
    fn others(&self) -> OtherWindows {
        if self.looks.fetch_add(1, Ordering::Relaxed) < self.from {
            OtherWindows::None
        } else {
            OtherWindows::Some
        }
    }
}

/// Starts nothing, and notes which copies `folder` holds each time it is asked to.
pub struct SeesCopies {
    folder: PathBuf,
    pub seen: Mutex<Vec<Vec<PathBuf>>>,
}

impl SeesCopies {
    pub fn of(folder: &Path) -> Self {
        Self {
            folder: folder.to_path_buf(),
            seen: Mutex::default(),
        }
    }
}

impl Launcher for SeesCopies {
    fn restart(&self, _: &Path, _: Option<&Path>) -> std::io::Result<()> {
        self.seen.lock().unwrap().push(copies(&self.folder));
        Ok(())
    }

    fn start_installer(
        &self,
        program: &Path,
        _: &[OsString],
        reopen: Option<&Path>,
    ) -> std::io::Result<()> {
        self.restart(program, reopen)
    }
}

/// An update in `dir` that waits for a restart, started through `launcher`, with another window
/// opening before the look numbered `from`. Returns the claim to hold until the quit.
pub fn updater(
    cx: &mut TestAppContext,
    dir: &Path,
    from: usize,
    launcher: Arc<dyn Launcher>,
) -> Claim {
    let updates = dir.join("updates");
    std::fs::create_dir(&updates).unwrap();
    let looks = AtomicUsize::new(0);
    ready_to_restart(Arc::new(OpensLater { looks, from }), launcher, &updates, cx)
}

/// Presses Restart now on a restored board and then Don't Save, with another window opening
/// before the look numbered `from`.
pub fn restart(cx: &mut TestAppContext, dir: &Path, from: usize) -> (VisualTestContext, PathBuf) {
    let launcher = SeesCopies::of(&dir.join("recovery"));
    let _claim = updater(cx, dir, from, Arc::new(launcher));
    let (mut window, _, copy) = restored(cx, dir);
    click(&mut window, "update-restart");
    cx.simulate_prompt_answer("Don't Save");
    cx.run_until_parked();
    (window, copy)
}

#[gpui_kit::test]
fn a_refused_restart_keeps_the_board_and_its_copy(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    // The first look, before the question, finds no other window; the one after it does.
    let (mut window, copy) = restart(cx, dir.path(), 1);
    assert_eq!(title(&mut window), "*mine.board - Placemat");
    assert_eq!(cx.read(quit_by), QuitBy::System);
    stays(&copy);
    assert!(!cx.update(|cx| updates::restart_now(cx, None)));
}

#[gpui_kit::test]
fn a_restart_that_goes_ahead_lets_go(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (_window, copy) = restart(cx, dir.path(), usize::MAX);
    assert_eq!(cx.read(quit_by), QuitBy::App);
    gone(&copy);
}
