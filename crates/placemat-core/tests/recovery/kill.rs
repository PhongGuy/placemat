//! A process that ends without warning leaves a whole board to offer.

use std::fs;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use placemat_core::board::Board;
use placemat_core::recovery::{Keeper, Status};

use crate::board_util::labelled;
use crate::util::{copied, found, named, names, only_copy, until};

const FOLDER: &str = "PLACEMAT_TEST_RECOVERY_FOLDER";
const TASK: &str = "PLACEMAT_TEST_RECOVERY_TASK";

/// How long a child lives if nobody ends it.
const LIFE: Duration = Duration::from_secs(60);

/// About 300 kB when written, so that a kill often lands inside a write.
fn big(fill: char) -> Board {
    let mut b = Board::new();
    for k in 0..1_000 {
        b.insert(labelled(&format!("e{k}"), fill.to_string().repeat(150)))
            .unwrap();
    }
    b
}

#[test]
#[ignore = "runs only as the kill tests' child process"]
fn child_copies() {
    let (Some(folder), Ok(task)) = (std::env::var_os(FOLDER), std::env::var(TASK)) else {
        return;
    };
    let end = Instant::now() + LIFE;
    let keeper = Keeper::new(Some(folder.clone().into()));
    let copy = |fill| assert_eq!(copied(&keeper, big(fill), named("x.board")), Status::Idle);
    match task.as_str() {
        "once" => copy('n'),
        "adopt" => {
            let offer = found(Path::new(&folder), 1).remove(0);
            assert_eq!(offer.restore().unwrap().loaded.board, big('n'));
            keeper.adopt(offer);
            copy('o');
        }
        _ => {
            while Instant::now() < end {
                copy('n');
                copy('o');
            }
        }
    }
    std::thread::sleep(end.saturating_duration_since(Instant::now()));
}

/// A child process, killed when dropped so that a failed test leaves none behind.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Running {
    /// Starts a child that does `task` in `folder`.
    fn start(folder: &Path, task: &str) -> Self {
        let child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "kill::child_copies",
                "--ignored",
                "--test-threads=1",
            ])
            .env(FOLDER, folder)
            .env(TASK, task)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        Self(child)
    }

    /// The same, once the first copy is there.
    fn copying(folder: &Path, task: &str) -> Self {
        let child = Self::start(folder, task);
        until("the child's first copy", || {
            names(folder).iter().any(|n| n.ends_with(".board"))
        });
        child
    }

    /// Ends the process, by force or as a session manager asks it to. Elsewhere than on Unix there
    /// is only force. Fails if the child had ended by a panic of its own.
    fn end(mut self, force: bool) -> ExitStatus {
        if force || cfg!(not(unix)) {
            self.0.kill().unwrap();
        } else {
            let pid = self.0.id().to_string();
            let sent = Command::new("kill").args(["-TERM", &pid]).status().unwrap();
            assert!(sent.success(), "kill -TERM failed");
        }
        let mut ended = None;
        until("the child ends", || {
            ended = self.0.try_wait().unwrap();
            ended.is_some()
        });
        let ended = ended.unwrap();
        // What a test binary exits with when a test in it failed.
        assert_ne!(ended.code(), Some(101), "the child panicked");
        ended
    }
}

#[test]
fn a_process_ended_after_a_copy_leaves_it_to_offer() {
    for force in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let ended = Running::copying(dir.path(), "once").end(force);
        assert!(!ended.success(), "{ended:?}");
        let entry = found(dir.path(), 1).remove(0);
        assert_eq!(entry.name(), Some("x.board"));
        assert_eq!(entry.restore().unwrap().loaded.board, big('n'));
    }
}

/// Whether a copy is being written in `folder`.
fn writing(folder: &Path) -> bool {
    names(folder).iter().any(|n| n.starts_with('.'))
}

#[test]
fn a_process_ended_during_copies_leaves_one_whole_board() {
    let boards = [big('n'), big('o')];
    for round in 0..20 {
        let dir = tempfile::tempdir().unwrap();
        let child = Running::copying(dir.path(), "loop");
        std::thread::sleep(Duration::from_millis(fastrand::u64(..40)));
        // Half the rounds end it with a temp file there, so inside a write; the rest anywhere.
        let deadline = Instant::now() + Duration::from_millis(200);
        while round % 4 < 2 && !writing(dir.path()) && Instant::now() < deadline {}
        let ended = child.end(round % 2 == 0);
        assert!(!ended.success(), "round {round}: {ended:?}");
        let entry = found(dir.path(), 1).remove(0);
        let board = entry.restore().unwrap().loaded.board;
        assert!(
            boards.contains(&board),
            "round {round}: not a board that was copied"
        );
        let left = names(dir.path());
        assert_eq!(left.len(), 2, "round {round}: {left:?}");
    }
}

// The app keeps copying into the entry it gave back, and is killed again.
#[test]
fn a_restored_copy_survives_a_second_kill() {
    let dir = tempfile::tempdir().unwrap();
    Running::copying(dir.path(), "once").end(true);
    let copy = only_copy(dir.path());
    let second = Running::start(dir.path(), "adopt");
    let later = "o".repeat(150);
    until("the second child's copy", || {
        fs::read_to_string(&copy).is_ok_and(|text| text.contains(&later))
    });
    let ended = second.end(true);
    assert!(!ended.success(), "{ended:?}");
    let entry = found(dir.path(), 1).remove(0);
    assert_eq!(entry.file(), copy);
    assert_eq!(entry.restore().unwrap().loaded.board, big('o'));
    let left = names(dir.path());
    assert_eq!(left.len(), 2, "{left:?}");
}
