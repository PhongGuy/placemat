//! Shared by the recovery tests. Every folder is a fresh temp folder, never the real one.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use placemat_core::board::{Board, DiskStamp, save_bytes_exact};
use placemat_core::recovery::{Found, Keeper, Origin, Status, scan};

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

/// The origin of a board whose file `path` was last seen as `base`, the file it leads to being the
/// one the user chose.
pub fn from_file(path: &Path, base: &DiskStamp) -> Origin {
    Origin::of_file(
        path.to_path_buf(),
        base.target().to_path_buf(),
        base.clone(),
    )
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

/// An entry's nonce for files a test makes by hand.
pub const NONCE: &str = "0123456789abcdef";

/// A copy as Placemat writes it: `text` and a last line naming `name`, made `time` seconds in.
pub fn copy_text(text: &str, name: &str, time: u64) -> String {
    format!(
        "{text}// placemat-recovery {{\"version\":1,\"name\":\"{name}\",\"path\":null,\"target\":null,\"base\":null,\"time\":{time}}}\n"
    )
}

/// Leaves `text` in a temp file named as a killed write of the entry `nonce` names one.
pub fn leave_temp(folder: &Path, nonce: &str, text: &str) -> PathBuf {
    let before = names(folder);
    let mut temp = None;
    let target = folder.join(format!("{nonce}.board"));
    let withdrawn = save_bytes_exact(&target, b"", || {
        temp = names(folder).into_iter().find(|n| !before.contains(n));
        false
    });
    assert!(withdrawn.is_err(), "{withdrawn:?}");
    let temp = folder.join(temp.unwrap());
    std::fs::write(&temp, text).unwrap();
    temp
}

/// Sets when `path` was last changed to `ago` before now.
pub fn age(path: &Path, ago: Duration) {
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_modified(SystemTime::now() - ago).unwrap();
}

/// Plays another window that finds `copy` without its lock file and takes the entry: gives the
/// lock file it made and holds.
pub fn take_over(copy: &Path) -> std::fs::File {
    // Long enough for the new lock file to get another time than the old one.
    std::thread::sleep(Duration::from_millis(50));
    let path = copy.with_extension("lock");
    std::fs::remove_file(&path).unwrap();
    let lock = std::fs::File::create_new(&path).unwrap();
    lock.try_lock().unwrap();
    lock
}

/// The entries that are free now, newest first. Fails if the scan had to leave one alone.
pub fn free(folder: &Path) -> Vec<Found> {
    let scan = scan(folder).unwrap();
    assert!(scan.unread.is_empty(), "left alone: {:?}", scan.unread);
    scan.offers
}

/// Scans until `want` entries are free. A keeper's thread, or a child another test is just
/// starting, may hold a lock a moment longer.
pub fn found(folder: &Path, want: usize) -> Vec<Found> {
    let mut found = Vec::new();
    until("the entries are free", || {
        found = Vec::new();
        found = free(folder);
        found.len() == want
    });
    found
}

/// Every file in `folder`, sorted: its name, its bytes and when it was last changed.
#[cfg(unix)]
pub fn state(folder: &Path) -> Vec<(String, Vec<u8>, SystemTime)> {
    let file = |name: String| {
        let path = folder.join(&name);
        let changed = std::fs::metadata(&path).unwrap().modified().unwrap();
        (name, std::fs::read(&path).unwrap(), changed)
    };
    names(folder).into_iter().map(file).collect()
}

/// Runs `act` with the mode of `path` set to `mode`, then puts the one before it back.
#[cfg(unix)]
pub fn with_mode<T>(path: &Path, mode: u32, act: impl FnOnce() -> T) -> T {
    use std::os::unix::fs::PermissionsExt as _;
    let before = std::fs::metadata(path).unwrap().permissions();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    let result = act();
    std::fs::set_permissions(path, before).unwrap();
    result
}
