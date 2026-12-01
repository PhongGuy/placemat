//! A save killed at a random moment leaves the old or the new board, never a torn one.

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use placemat_core::board::{Board, load, save, write};

use crate::util::labelled;

const TARGET_VAR: &str = "PLACEMAT_CRASH_TARGET";

/// About 1.5 MB when written: 5,000 labelled shapes whose 150-byte labels differ by `fill`.
fn big(fill: char) -> Board {
    let mut b = Board::new();
    for k in 0..5_000 {
        b.insert(labelled(&format!("e{k}"), fill.to_string().repeat(150)))
            .unwrap();
    }
    b
}

#[test]
#[ignore = "runs only as the crash test's child process"]
fn child_saves_in_a_loop() {
    let Some(path) = std::env::var_os(TARGET_VAR) else {
        return;
    };
    let boards = [big('n'), big('o')];
    let end = Instant::now() + Duration::from_secs(30);
    let mut i = 0usize;
    while Instant::now() < end {
        save(Path::new(&path), &boards[i % 2]).unwrap();
        i += 1;
    }
}

#[test]
fn a_killed_save_leaves_the_old_or_the_new_board() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("big.board");
    let new = write(&big('n')).unwrap();
    let old = write(&big('o')).unwrap();
    fs::write(&path, &old).unwrap();
    let start = Instant::now();
    save(&path, &big('n')).unwrap();
    let one = start.elapsed();
    let exe = std::env::current_exe().unwrap();
    for round in 0..20 {
        fs::write(&path, &old).unwrap();
        let mut child = Command::new(&exe)
            .args([
                "--exact",
                "crash::child_saves_in_a_loop",
                "--ignored",
                "--test-threads=1",
            ])
            .env(TARGET_VAR, &path)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        // Wait (at most 10 s) for the child's first save to land, so the kill falls inside its loop.
        let ready = Instant::now() + Duration::from_secs(10);
        while fs::read_to_string(&path).unwrap() != new && Instant::now() < ready {
            std::thread::sleep(Duration::from_millis(1));
        }
        std::thread::sleep(one.mul_f64(fastrand::f64() * 2.0));
        child.kill().unwrap();
        child.wait().unwrap();
        let now = fs::read_to_string(&path).unwrap();
        assert!(
            now == old || now == new,
            "round {round}: a torn board of {} bytes",
            now.len()
        );
        assert!(load(now.as_bytes()).is_ok(), "round {round}");
    }
    for entry in fs::read_dir(dir.path()).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        assert!(
            name == "big.board" || (name.starts_with(".big.board.") && name.ends_with(".tmp")),
            "unexpected leftover {name}"
        );
    }
}

// The test profile optimises placemat-core; these fail if that ever drops its runtime checks.
#[test]
fn test_builds_keep_debug_assertions() {
    const { assert!(cfg!(debug_assertions)) };
}

#[test]
#[should_panic(expected = "overflow")]
fn test_builds_keep_overflow_checks() {
    let x = std::hint::black_box(u8::MAX);
    let _ = x + 1;
}
