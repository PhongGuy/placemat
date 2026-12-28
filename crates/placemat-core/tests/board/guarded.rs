//! Saving only while the file still matches the stamp it was read with.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use placemat_core::board::{
    Board, DiskCheck, DiskStamp, Expect, LIMITS, SaveError, Saved, check, load, read_file_stamped,
    save, save_bytes, save_expecting, write,
};
use sha2::{Digest as _, Sha256};

use crate::util::{newer_board, rect};

/// One box at `x`. 0, 50 and 700 each write a different number of bytes; 0 and 1 the same.
fn board(x: i32) -> Board {
    let mut b = Board::new();
    b.insert(rect("a", x, 0)).unwrap();
    b
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into())
        .collect();
    v.sort();
    v
}

/// Expects what `stamp` saw, where it saw it.
fn seen(stamp: &DiskStamp) -> Expect<'_> {
    Expect::new(stamp.target(), Some(stamp))
}

/// Expects `target`, where no content was seen.
fn unseen(target: &Path) -> Expect<'_> {
    Expect::new(target, None)
}

/// The stamp of what the guard found, for a save it refused as changed.
fn refused(r: Result<Saved, SaveError>) -> DiskStamp {
    match r {
        Err(SaveError::Changed(found)) => *found,
        other => panic!("not refused as changed: {other:?}"),
    }
}

/// The file a save refused as moved would have reached.
fn moved(r: Result<Saved, SaveError>) -> PathBuf {
    match r {
        Err(SaveError::Moved { now, .. }) => now,
        other => panic!("not refused as moved: {other:?}"),
    }
}

#[test]
fn an_untouched_file_is_replaced_and_the_new_stamp_reads_same() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    save(&path, &board(0)).unwrap();
    let (_, stamp) = read_file_stamped(&path).unwrap();
    let saved = save_expecting(&path, &board(50), seen(&stamp)).unwrap();
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        write(&board(50)).unwrap()
    );
    let got = check(&path, &saved.disk).unwrap();
    assert!(
        matches!(got, DiskCheck::Same | DiskCheck::Touched(_)),
        "{got:?}"
    );
    assert_eq!(names(dir.path()), ["x.board"]);
}

#[test]
fn an_outside_write_is_refused_and_its_bytes_stay() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    save(&path, &board(0)).unwrap();
    let (_, stamp) = read_file_stamped(&path).unwrap();
    let outside = write(&board(700)).unwrap();
    fs::write(&path, &outside).unwrap();
    let now = refused(save_expecting(&path, &board(50), seen(&stamp)));
    assert_eq!(check(&path, &now).unwrap(), DiskCheck::Same);
    assert_eq!(fs::read_to_string(&path).unwrap(), outside);
    assert_eq!(names(dir.path()), ["x.board"], "no temp file is left");
}

#[test]
fn a_same_size_rewrite_with_its_mtime_restored_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    save(&path, &board(0)).unwrap();
    let (_, stamp) = read_file_stamped(&path).unwrap();
    let mtime = fs::metadata(&path).unwrap().modified().unwrap();
    let outside = write(&board(1)).unwrap();
    assert_eq!(outside.len(), write(&board(0)).unwrap().len());
    // Overwritten in place: the same inode and size, and then the same mtime.
    let mut f = fs::File::options().write(true).open(&path).unwrap();
    f.write_all(outside.as_bytes()).unwrap();
    f.set_modified(mtime).unwrap();
    drop(f);
    if cfg!(unix) {
        assert_eq!(
            check(&path, &stamp).unwrap(),
            DiskCheck::Same,
            "the metadata shortcut cannot see this change"
        );
    }
    refused(save_expecting(&path, &board(50), seen(&stamp)));
    assert_eq!(fs::read_to_string(&path).unwrap(), outside);
    assert_eq!(names(dir.path()), ["x.board"], "no temp file is left");
}

#[test]
#[ignore = "measurement, run by hand: CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS=true heavy cargo test --release -p placemat-core --test board guarded::the_cost -- --ignored --nocapture"]
fn the_cost_of_rereading_a_board_at_the_size_limit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("limit.board");
    fs::write(&path, vec![b'a'; LIMITS.hard_bytes]).unwrap();
    let mut runs = Vec::new();
    for _ in 0..10 {
        let start = Instant::now();
        let bytes = fs::read(&path).unwrap();
        let read = start.elapsed();
        let digest = Sha256::digest(&bytes);
        runs.push((start.elapsed(), read, digest[0]));
    }
    runs.sort();
    let (total, read, _) = runs[runs.len() / 2];
    println!(
        "median of 10 at {} bytes: read {read:?}, read + SHA-256 {total:?}",
        LIMITS.hard_bytes
    );
}

#[test]
fn a_stale_stamp_is_refused_after_the_callers_own_save() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    save(&path, &board(0)).unwrap();
    let (_, stamp) = read_file_stamped(&path).unwrap();
    save_expecting(&path, &board(50), seen(&stamp)).unwrap();
    refused(save_expecting(&path, &board(700), seen(&stamp)));
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        write(&board(50)).unwrap()
    );
}

#[test]
fn a_deleted_file_is_written_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    let stamp = save(&path, &board(0)).unwrap().disk;
    fs::remove_file(&path).unwrap();
    save_expecting(&path, &board(50), seen(&stamp)).unwrap();
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        write(&board(50)).unwrap()
    );
    assert_eq!(names(dir.path()), ["x.board"]);
}

#[test]
fn a_touch_with_the_same_bytes_still_saves() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    save(&path, &board(0)).unwrap();
    let (_, stamp) = read_file_stamped(&path).unwrap();
    let f = fs::File::options().write(true).open(&path).unwrap();
    f.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000))
        .unwrap();
    drop(f);
    save_expecting(&path, &board(50), seen(&stamp)).unwrap();
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        write(&board(50)).unwrap()
    );
}

#[test]
fn a_stamp_of_another_file_with_equal_bytes_is_refused_as_moved() {
    let dir = tempfile::tempdir().unwrap();
    let (one, two) = (dir.path().join("one.board"), dir.path().join("two.board"));
    let stamp = save(&one, &board(0)).unwrap().disk;
    save(&two, &board(0)).unwrap();
    let now = moved(save_expecting(&two, &board(50), seen(&stamp)));
    assert_eq!(now, fs::canonicalize(&two).unwrap());
    assert_eq!(fs::read_to_string(&two).unwrap(), write(&board(0)).unwrap());
}

#[test]
fn a_file_nobody_has_seen_is_refused_as_changed_and_stays() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    fs::write(&path, "not a board").unwrap();
    let target = fs::canonicalize(&path).unwrap();
    let now = refused(save_expecting(&path, &board(50), unseen(&target)));
    assert_eq!(check(&path, &now).unwrap(), DiskCheck::Same);
    assert_eq!(fs::read_to_string(&path).unwrap(), "not a board");
    assert_eq!(names(dir.path()), ["x.board"], "no temp file is left");
}

#[test]
fn a_read_only_board_is_refused_before_any_file_work() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    let newer = newer_board(&write(&board(0)).unwrap());
    fs::write(&path, &newer).unwrap();
    let (_, stamp) = read_file_stamped(&path).unwrap();
    let loaded = load(newer.as_bytes()).unwrap();
    let got = save_expecting(&path, &loaded.board, seen(&stamp));
    assert!(matches!(got, Err(SaveError::Write(_))), "{got:?}");
    assert_eq!(fs::read_to_string(&path).unwrap(), newer);
    assert_eq!(names(dir.path()), ["x.board"]);
}

/// `one.board` and `two.board` in a new folder, and `link.board` leading to the first.
#[cfg(unix)]
fn linked() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    let (one, two, link) = (
        root.join("one.board"),
        root.join("two.board"),
        root.join("link.board"),
    );
    save(&one, &board(0)).unwrap();
    save(&two, &board(700)).unwrap();
    std::os::unix::fs::symlink(&one, &link).unwrap();
    (dir, one, two, link)
}

/// Makes `link` lead to `to`.
#[cfg(unix)]
fn repoint(link: &Path, to: &Path) {
    fs::remove_file(link).unwrap();
    std::os::unix::fs::symlink(to, link).unwrap();
}

#[cfg(unix)]
#[test]
fn a_retargeted_link_is_refused_and_neither_file_is_written() {
    let (_dir, one, two, link) = linked();
    let (_, stamp) = read_file_stamped(&link).unwrap();
    repoint(&link, &two);
    for expect in [seen(&stamp), unseen(&one)] {
        assert_eq!(moved(save_expecting(&link, &board(50), expect)), two);
    }
    assert_eq!(fs::read_to_string(&one).unwrap(), write(&board(0)).unwrap());
    assert_eq!(
        fs::read_to_string(&two).unwrap(),
        write(&board(700)).unwrap()
    );
}

/// A board saved through the folder link `boards` and then removed, after which `boards` leads
/// to the empty folder `new`: the board's path, its stamp and `new`.
#[cfg(unix)]
fn gone_and_folder_moved(root: &Path) -> (PathBuf, DiskStamp, PathBuf) {
    let root = fs::canonicalize(root).unwrap();
    let (old, new, link) = (root.join("old"), root.join("new"), root.join("boards"));
    fs::create_dir(&old).unwrap();
    fs::create_dir(&new).unwrap();
    std::os::unix::fs::symlink(&old, &link).unwrap();
    let path = link.join("x.board");
    let stamp = stamp_of_removed(&path);
    repoint(&link, &new);
    (path, stamp, new)
}

#[cfg(unix)]
#[test]
fn a_gone_file_whose_folder_link_moved_is_refused_and_not_created_elsewhere() {
    let dir = tempfile::tempdir().unwrap();
    let (path, stamp, new) = gone_and_folder_moved(dir.path());
    let now = moved(save_expecting(&path, &board(50), seen(&stamp)));
    assert_eq!(now, new.join("x.board"));
    assert!(names(&new).is_empty(), "nothing in the new folder");
    let old = dir.path().join("old");
    assert!(names(&old).is_empty(), "nothing in the old folder");
}

/// A stamp of a board saved at `path` and then removed, so something else can take its place.
fn stamp_of_removed(path: &Path) -> DiskStamp {
    let stamp = save(path, &board(0)).unwrap().disk;
    fs::remove_file(path).unwrap();
    stamp
}

#[test]
fn a_directory_at_the_path_is_not_a_file_and_nothing_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    let stamp = stamp_of_removed(&path);
    fs::create_dir(&path).unwrap();
    let got = save_expecting(&path, &board(50), seen(&stamp));
    assert!(matches!(got, Err(SaveError::NotAFile)), "{got:?}");
    assert!(names(&path).is_empty(), "nothing went into the directory");
    assert_eq!(names(dir.path()), ["x.board"]);
}

#[test]
fn a_missing_parent_folder_is_an_io_error_and_nothing_is_created() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("gone");
    fs::create_dir(&folder).unwrap();
    let path = folder.join("x.board");
    let stamp = stamp_of_removed(&path);
    fs::remove_dir(&folder).unwrap();
    let got = save_expecting(&path, &board(50), seen(&stamp));
    let Err(SaveError::Io(e)) = &got else {
        panic!("not an I/O error: {got:?}");
    };
    assert_eq!(e.kind(), std::io::ErrorKind::NotFound);
    assert!(names(dir.path()).is_empty(), "nothing was created");
}

#[cfg(unix)]
#[test]
fn a_dangling_link_is_not_a_file_and_its_target_is_not_created() {
    let dir = tempfile::tempdir().unwrap();
    let link = dir.path().join("link.board");
    let stamp = stamp_of_removed(&link);
    std::os::unix::fs::symlink(dir.path().join("nowhere.board"), &link).unwrap();
    let got = save_expecting(&link, &board(50), seen(&stamp));
    assert!(matches!(got, Err(SaveError::NotAFile)), "{got:?}");
    assert_eq!(names(dir.path()), ["link.board"]);
}

#[cfg(unix)]
#[test]
fn a_fifo_at_the_path_is_not_a_file_and_the_save_does_not_block() {
    let dir = tempfile::tempdir().unwrap();
    let fifo = dir.path().join("pipe.board");
    let stamp = stamp_of_removed(&fifo);
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap();
    assert!(made.success(), "mkfifo failed");
    let got = save_expecting(&fifo, &board(50), seen(&stamp));
    assert!(matches!(got, Err(SaveError::NotAFile)), "{got:?}");
    assert_eq!(names(dir.path()), ["pipe.board"]);
}

// The two chmod tests below are defeated by root, which ignores the modes.
#[cfg(unix)]
#[test]
fn an_unreadable_file_is_unchecked_and_its_bytes_stay() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    let stamp = save(&path, &board(0)).unwrap().disk;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    let got = save_expecting(&path, &board(50), seen(&stamp));
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let Err(SaveError::Unchecked(e)) = &got else {
        panic!("not unchecked: {got:?}");
    };
    assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied);
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        write(&board(0)).unwrap()
    );
    assert_eq!(names(dir.path()), ["x.board"], "no temp file is left");
}

#[cfg(unix)]
#[test]
fn a_folder_that_refuses_the_write_is_an_io_error_and_not_unchecked() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    let stamp = save(&path, &board(0)).unwrap().disk;
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o500)).unwrap();
    let got = save_expecting(&path, &board(50), seen(&stamp));
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let Err(SaveError::Io(e)) = &got else {
        panic!("not an I/O error: {got:?}");
    };
    assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied);
}

#[cfg(unix)]
#[test]
fn a_save_through_a_link_replaces_its_target_and_keeps_the_link() {
    let dir = tempfile::tempdir().unwrap();
    let (real, link) = (dir.path().join("real.board"), dir.path().join("link.board"));
    save(&real, &board(0)).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let (_, stamp) = read_file_stamped(&link).unwrap();
    save_expecting(&link, &board(50), seen(&stamp)).unwrap();
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(fs::symlink_metadata(&real).unwrap().file_type().is_file());
    assert_eq!(
        fs::read_to_string(&real).unwrap(),
        write(&board(50)).unwrap()
    );
    assert_eq!(names(dir.path()), ["link.board", "real.board"]);
}

#[test]
fn a_file_grown_past_the_size_cap_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    // One byte past the cap is as far as the check reads, so one more byte leaves the bytes it
    // hashes the same and only the length tells the two files apart.
    let stamp = save_bytes(&path, &vec![b'a'; LIMITS.hard_bytes + 1])
        .unwrap()
        .disk;
    let mut f = fs::File::options().append(true).open(&path).unwrap();
    f.write_all(b"a").unwrap();
    drop(f);
    refused(save_expecting(&path, &board(50), seen(&stamp)));
    let len = fs::metadata(&path).unwrap().len();
    assert_eq!(len, u64::try_from(LIMITS.hard_bytes).unwrap() + 2);
    assert_eq!(names(dir.path()), ["x.board"], "no temp file is left");
}

#[test]
fn a_file_exactly_at_the_size_cap_saves() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    let stamp = save_bytes(&path, &vec![b'a'; LIMITS.hard_bytes])
        .unwrap()
        .disk;
    save_expecting(&path, &board(50), seen(&stamp)).unwrap();
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        write(&board(50)).unwrap()
    );
    assert_eq!(names(dir.path()), ["x.board"]);
}

/// Where a save refused as moved would have landed, and what was seen there.
#[cfg(unix)]
fn moved_and_seen(r: Result<Saved, SaveError>) -> (PathBuf, Option<DiskStamp>) {
    match r {
        Err(SaveError::Moved { now, seen }) => (now, seen.map(|s| *s)),
        other => panic!("not refused as moved: {other:?}"),
    }
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt as _;
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

#[cfg(unix)]
#[test]
fn a_confirmed_move_writes_the_new_file_while_it_is_as_seen() {
    let (_dir, one, two, link) = linked();
    let (_, stamp) = read_file_stamped(&link).unwrap();
    repoint(&link, &two);
    let (now, found) = moved_and_seen(save_expecting(&link, &board(50), seen(&stamp)));
    assert_eq!(now, two);
    let found = found.unwrap();
    assert_eq!(found.target(), two);
    save_expecting(&link, &board(50), seen(&found)).unwrap();
    assert_eq!(
        fs::read_to_string(&two).unwrap(),
        write(&board(50)).unwrap()
    );
    assert_eq!(fs::read_to_string(&one).unwrap(), write(&board(0)).unwrap());
}

#[cfg(unix)]
#[test]
fn a_change_to_the_new_file_after_the_move_was_seen_is_refused() {
    let (_dir, _one, two, link) = linked();
    let (_, stamp) = read_file_stamped(&link).unwrap();
    repoint(&link, &two);
    let (_, found) = moved_and_seen(save_expecting(&link, &board(50), seen(&stamp)));
    let outside = write(&board(1)).unwrap();
    fs::write(&two, &outside).unwrap();
    refused(save_expecting(&link, &board(50), seen(&found.unwrap())));
    assert_eq!(fs::read_to_string(&two).unwrap(), outside);
}

#[cfg(unix)]
#[test]
fn a_second_move_is_refused_with_a_stamp_of_the_third_file() {
    let (_dir, one, two, link) = linked();
    let three = one.with_file_name("three.board");
    save(&three, &board(1)).unwrap();
    let (_, stamp) = read_file_stamped(&link).unwrap();
    repoint(&link, &two);
    let (_, found) = moved_and_seen(save_expecting(&link, &board(50), seen(&stamp)));
    repoint(&link, &three);
    let again = save_expecting(&link, &board(50), seen(&found.unwrap()));
    let (now, found) = moved_and_seen(again);
    assert_eq!(now, three);
    assert_eq!(check(&three, &found.unwrap()).unwrap(), DiskCheck::Same);
}

#[cfg(unix)]
#[test]
fn a_move_to_a_missing_file_writes_it_only_while_it_is_missing() {
    let dir = tempfile::tempdir().unwrap();
    let (path, stamp, _) = gone_and_folder_moved(dir.path());
    let (now, found) = moved_and_seen(save_expecting(&path, &board(50), seen(&stamp)));
    assert_eq!(found, None, "there was nothing to see");
    let outside = write(&board(700)).unwrap();
    fs::write(&now, &outside).unwrap();
    refused(save_expecting(&path, &board(50), unseen(&now)));
    assert_eq!(fs::read_to_string(&now).unwrap(), outside);
    fs::remove_file(&now).unwrap();
    save_expecting(&path, &board(50), unseen(&now)).unwrap();
    assert_eq!(
        fs::read_to_string(&now).unwrap(),
        write(&board(50)).unwrap()
    );
}

// The tests below use chmod, which root defeats.
#[cfg(unix)]
#[test]
fn a_move_to_an_unreadable_file_is_unchecked_before_it_is_written() {
    let (_dir, _one, two, link) = linked();
    let (_, stamp) = read_file_stamped(&link).unwrap();
    repoint(&link, &two);
    set_mode(&two, 0o000);
    let (now, found) = moved_and_seen(save_expecting(&link, &board(50), seen(&stamp)));
    assert_eq!((now, found), (two.clone(), None));
    let got = save_expecting(&link, &board(50), unseen(&two));
    assert!(matches!(got, Err(SaveError::Unchecked(_))), "{got:?}");
    let mut accepted = unseen(&two);
    accepted.unread_ok = true;
    save_expecting(&link, &board(50), accepted).unwrap();
    set_mode(&two, 0o600);
    assert_eq!(
        fs::read_to_string(&two).unwrap(),
        write(&board(50)).unwrap()
    );
}

#[cfg(unix)]
#[test]
fn an_accepted_unreadable_file_is_written_while_it_stays_unreadable() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    let stamp = save(&path, &board(0)).unwrap().disk;
    let mut accepted = seen(&stamp);
    accepted.unread_ok = true;
    set_mode(&path, 0o000);
    save_expecting(&path, &board(50), accepted).unwrap();
    set_mode(&path, 0o600);
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        write(&board(50)).unwrap()
    );
}

#[test]
fn an_accepted_file_that_can_be_read_again_is_compared() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    let stamp = save(&path, &board(0)).unwrap().disk;
    let mut accepted = seen(&stamp);
    accepted.unread_ok = true;
    let outside = write(&board(700)).unwrap();
    fs::write(&path, &outside).unwrap();
    refused(save_expecting(&path, &board(50), accepted));
    assert_eq!(fs::read_to_string(&path).unwrap(), outside);
    fs::write(&path, write(&board(0)).unwrap()).unwrap();
    save_expecting(&path, &board(50), accepted).unwrap();
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        write(&board(50)).unwrap()
    );
}
