//! Shared by the recovery tests: copies made through the core in a fresh folder.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use placemat_core::board::{
    Board, Boxed, Element, ElementId, Kind, Point, Seed, Size, ZKey, save_bytes_exact, write,
};
use placemat_core::recovery::{Keeper, Origin, Status, scan};

const LONG: Duration = Duration::from_secs(20);

/// Waits until `done`, failing after 20 s.
pub fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + LONG;
    while !done() {
        assert!(Instant::now() < deadline, "never happened: {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// A board of `n` boxes side by side.
pub fn boxes(n: i32) -> Board {
    let mut board = Board::new();
    for i in 1..=n {
        board
            .insert(Element::new(
                ElementId::new(&format!("b{i}")).unwrap(),
                Seed::new(1).unwrap(),
                ZKey::new(&format!("a{i}")).unwrap(),
                Kind::Rect(Boxed::new(Point::new(i * 300, 0), Size::new(200, 100))),
            ))
            .unwrap();
    }
    board
}

/// The origin of a board whose file was called `name` but cannot be named any more.
pub fn named(name: &str) -> Origin {
    let mut origin = Origin::default();
    origin.name = Some(name.to_owned());
    origin
}

/// Leaves a copy of `board` in `folder` as a Placemat that was killed does. Returns its path.
pub fn leave(folder: &Path, board: Board, origin: Origin) -> PathBuf {
    let before = copies(folder);
    let keeper = Keeper::new(Some(folder.to_path_buf()));
    let copied = keeper.finish(Some((board, origin)), LONG);
    assert_eq!(copied, Status::Idle, "no copy was made");
    drop(keeper);
    let mut made = copies(folder);
    made.retain(|copy| !before.contains(copy));
    let [copy] = made.try_into().unwrap();
    until("the keeper lets go of its lock", || is_free(&copy));
    copy
}

/// Leaves a copy named `name` as made `time` seconds into 1970, in the entry `digit` repeated.
pub fn leave_at(folder: &Path, digit: char, name: &str, time: u64) -> PathBuf {
    let copy = folder.join(format!("{}.board", String::from(digit).repeat(16)));
    let text = write(&boxes(1)).unwrap()
        + &format!(
            "// placemat-recovery {{\"version\":1,\"name\":\"{name}\",\"path\":null,\
             \"target\":null,\"base\":null,\"time\":{time}}}\n"
        );
    put(&copy, &text);
    copy
}

/// Writes `text` to `path`, whose folder is made if it is missing.
pub fn put(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    save_bytes_exact(path, text.as_bytes(), || true).unwrap();
}

/// The copies in `folder`, sorted.
pub fn copies(folder: &Path) -> Vec<PathBuf> {
    let files = std::fs::read_dir(folder).into_iter().flatten();
    let mut copies: Vec<PathBuf> = files.map(|file| file.unwrap().path()).collect();
    copies.retain(|path| path.extension().is_some_and(|e| e == "board"));
    copies.sort();
    copies
}

/// Whether nobody holds the lock of `copy`.
pub fn is_free(copy: &Path) -> bool {
    let lock = std::fs::File::open(copy.with_extension("lock")).unwrap();
    lock.try_lock().is_ok()
}

/// What another window's look into `folder` would offer now.
pub fn free_names(folder: &Path) -> Vec<String> {
    let offers = scan(folder).unwrap().offers;
    offers
        .iter()
        .map(|found| found.name().unwrap_or("").to_owned())
        .collect()
}
