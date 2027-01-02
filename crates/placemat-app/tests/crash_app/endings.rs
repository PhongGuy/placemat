//! What a crash waits for, what it costs, and what it may never cost: an unsaved board.

use std::fs;
use std::panic::catch_unwind;
use std::path::Path;
use std::time::{Duration, Instant};

use placemat_app::recovery::{Recovery, init_in};
use placemat_core::board::{
    Board, Boxed, Element, ElementId, Kind, LIMITS, Point, Seed, Size, ZKey,
};
use placemat_core::crash::{latest, turn};
use placemat_core::recovery::{Origin, Status, scan};
use placemat_core::writes::InFlight;

use crate::child::{crashing, note, play, play_in};
use crate::hook::{CRASHES, WAIT, files, hooked, line, panic_in_c, start_write};

/// In the folder, the board's name, its text and the panic's message, and never in a report.
const CANARY: &str = "canary";

/// This file, as a report names it.
const HERE: &str = "crates/placemat-app/tests/crash_app/endings.rs:";

pub fn stuck(dir: &Path) {
    let at = dir.to_path_buf();
    hooked(
        dir,
        |_| {},
        async move |_| {
            std::mem::forget(InFlight::start());
            for which in ["first", "second"] {
                let start = Instant::now();
                assert!(catch_unwind(|| panic!("caught")).is_err(), "no panic");
                let took = start.elapsed();
                // 2.05 s by design; the rest is for a slow machine.
                let waited = if took < WAIT {
                    "no"
                } else if took < Duration::from_secs(5) {
                    "once"
                } else {
                    "too long"
                };
                note(&at, &format!("{which}: {waited}"));
            }
            panic!("in a task");
        },
    );
}

pub fn a_write_that_never_ends_costs_one_wait_and_no_more() {
    let ended = play("endings::stuck");
    ended.crashed();
    assert!(ended.noted("first: once"), "{:?}", ended.notes);
    assert!(ended.noted("second: no"), "{:?}", ended.notes);
    let report = ended.newest_report(2);
    assert!(
        line(&report, "Where: ").unwrap().starts_with(HERE),
        "{report}"
    );
}

pub fn two_crashes(dir: &Path) {
    let at = dir.to_path_buf();
    hooked(
        dir,
        |_| {},
        async move |cx| {
            // Keeps the first crash waiting until the second has come.
            let write = InFlight::start();
            std::thread::spawn(panic_in_c);
            while !files(&at).iter().any(|name| name.ends_with(".json")) {
                let timer = cx.background_executor().timer(Duration::from_millis(5));
                timer.await;
            }
            note(&at, "second");
            start_write(&at);
            drop(write);
            panic!("in a task");
        },
    );
}

pub fn two_crashes_at_once_are_both_told_and_neither_cuts_the_wait() {
    let ended = play("endings::two_crashes");
    ended.crashed();
    assert!(ended.noted("second"), "one crash: {:?}", ended.notes);
    ended.landed();
    let report = ended.report();
    for name in ["Where: ", "Shortly before: "] {
        assert!(line(&report, name).is_some(), "{report}");
    }
    for thread in [" (main thread", " (background thread"] {
        assert!(report.contains(thread), "{report}");
    }
}

/// Panics when dropped, so an unwinding thread panics again.
struct Second;

impl Drop for Second {
    fn drop(&mut self) {
        panic!("the second");
    }
}

pub fn second_panic(dir: &Path) {
    hooked(
        dir,
        |_| {},
        async |cx| {
            std::thread::spawn(|| {
                let _second = Second;
                panic!("the first");
            });
            let timer = cx.background_executor().timer(Duration::from_secs(30));
            timer.await;
        },
    );
}

pub fn a_second_panic_while_unwinding_leaves_a_report() {
    let ended = play("endings::second_panic");
    ended.crashed();
    let report = ended.newest_report(2);
    let place = line(&report, "Where: ").unwrap();
    assert!(place.starts_with(HERE), "{report}");
    assert!(place.ends_with(" (background thread)"), "{report}");
    // Elsewhere it depends on the compiler whether the second one is reached.
    if cfg!(target_os = "linux") {
        let before = line(&report, "Shortly before: ").unwrap();
        assert!(before.starts_with(HERE), "{report}");
    }
}

pub fn no_report_is_written_while_off_or_without_a_folder() {
    let off = tempfile::tempdir().unwrap();
    turn(&off.path().join(CRASHES), false).unwrap();
    let ended = play_in(off, "hook::main_crash");
    ended.crashed();
    ended.landed();
    assert_eq!(files(ended.dir()), ["off"], "a report while off");

    let taken = tempfile::tempdir().unwrap();
    fs::create_dir(taken.path().join("state")).unwrap();
    fs::write(taken.path().join(CRASHES), "a file").unwrap();
    let ended = play_in(taken, "hook::main_crash");
    ended.crashed();
    ended.landed();
    ended.ended_early();
}

/// A board of `shapes` boxes whose labels say [`CANARY`].
fn board(shapes: usize) -> Board {
    let mut board = Board::new();
    for i in 0..shapes {
        let mut boxed = Boxed::new(Point::new(0, 0), Size::new(200, 100));
        boxed.label = Some(format!("{CANARY} {i}"));
        board
            .insert(Element::new(
                ElementId::new(&format!("b{i}")).unwrap(),
                Seed::new(1).unwrap(),
                ZKey::new("a1").unwrap(),
                Kind::Rect(boxed),
            ))
            .unwrap();
    }
    board
}

/// Asks for a copy of a board of `shapes` boxes, waits for it if `made`, and crashes.
fn crash_with_a_board(dir: &Path, shapes: usize, made: bool) {
    let (at, folder) = (dir.to_path_buf(), dir.join("recovery"));
    hooked(
        dir,
        move |cx| init_in(cx, Some(folder)),
        async move |cx| {
            let board = board(shapes);
            cx.update(|cx| {
                let mut origin = Origin::default();
                origin.name = Some(format!("{CANARY}.board"));
                let keeper = cx.global::<Recovery>().keeper();
                assert!(keeper.copy(board, origin), "no copy was asked for");
            });
            let status = |cx: &mut gpui_kit::App| cx.global::<Recovery>().keeper().status();
            while made && cx.update(status) != Status::Idle {
                cx.background_executor()
                    .timer(Duration::from_millis(5))
                    .await;
            }
            crashing(&at);
            panic!("{CANARY}");
        },
    );
}

/// The one board `dir` has a copy of.
fn recovered(dir: &Path) -> Board {
    let mut found = scan(&dir.join("recovery")).unwrap().offers;
    assert_eq!(found.len(), 1, "copies");
    found.remove(0).restore().unwrap().loaded.board
}

pub fn with_a_copy(dir: &Path) {
    crash_with_a_board(dir, 1, true);
}

pub fn an_unsaved_board_outlives_the_crash_and_is_not_in_the_report() {
    let dir = tempfile::Builder::new().prefix(CANARY).tempdir().unwrap();
    let ended = play_in(dir, "endings::with_a_copy");
    ended.crashed();
    assert!(recovered(ended.dir()) == board(1), "another board");

    let text = ended.report();
    let folder = ended.dir().join(CRASHES);
    let file = fs::read_to_string(folder.join(&files(ended.dir())[0])).unwrap();
    let link = latest(&folder).unwrap().unwrap().report().issue_url();
    for said in [text, file, link] {
        assert!(!said.contains(CANARY), "{said}");
    }
    // The same search finds it where it is meant to be.
    let out = fs::read_to_string(ended.dir().join("out")).unwrap();
    assert!(out.contains(CANARY), "no such message: {out}");
}

pub fn with_a_copy_queued(dir: &Path) {
    crash_with_a_board(dir, LIMITS.elements, false);
}

pub fn a_copy_still_queued_at_the_crash_is_made() {
    let ended = play("endings::with_a_copy_queued");
    ended.crashed();
    println!(
        "from the panic to the end, a copy made meanwhile: {:?}",
        ended.took.unwrap()
    );
    let whole = recovered(ended.dir()) == board(LIMITS.elements);
    assert!(whole, "another board");
    ended.report();
}
