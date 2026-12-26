//! Shared by the recovery tests. Every folder is a fresh temp folder, never the real one.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use placemat_core::board::Board;
use placemat_core::recovery::{Keeper, Origin, Status};

use crate::board_util::labelled;

/// A one-box board told apart by its label.
pub fn board(label: &str) -> Board {
    let mut b = Board::new();
    b.insert(labelled("a", label.to_owned())).unwrap();
    b
}

/// The origin of a board that had a file called `name` but has none now.
pub fn named(name: &str) -> Origin {
    let mut origin = Origin::default();
    origin.name = Some(name.to_owned());
    origin
}

/// Every name in `folder`, sorted; empty when the folder is missing.
pub fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// The one copy in `folder`.
pub fn only_copy(folder: &Path) -> PathBuf {
    let copies: Vec<String> = names(folder)
        .into_iter()
        .filter(|n| n.ends_with(".board"))
        .collect();
    assert_eq!(copies.len(), 1, "{copies:?}");
    folder.join(&copies[0])
}

/// Waits until `done`, failing after 20 s.
pub fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < deadline, "never happened: {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Copies `board` and waits for the result.
pub fn copied(keeper: &Keeper, board: Board, origin: Origin) -> Status {
    assert!(keeper.copy(board, origin), "another copy was running");
    until("the copy ends", || keeper.status() != Status::Working);
    keeper.status()
}
