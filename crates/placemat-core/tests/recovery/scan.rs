//! `scan`: which entries are offered, and in what order.

use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use placemat_core::board::write;
use placemat_core::recovery::{Keeper, scan};

use crate::board_util::newer_board;
#[cfg(unix)]
use crate::util::with_mode;
use crate::util::{
    NONCE, age, board, copied, copy_text, found, leave_temp, named, names, only_copy,
};

const HOUR: Duration = Duration::from_secs(3600);

/// A finished copy of a board labelled `label`, made `time` seconds in.
fn text(label: &str, time: u64) -> String {
    copy_text(
        &write(&board(label)).unwrap(),
        &format!("{label}.board"),
        time,
    )
}

fn put(folder: &Path, name: &str, text: &str) {
    fs::write(folder.join(name), text).unwrap();
}

#[test]
fn a_missing_or_empty_folder_holds_nothing_and_a_file_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    assert!(scan(&dir.path().join("none")).unwrap().is_empty());
    assert!(scan(dir.path()).unwrap().is_empty());
    put(dir.path(), "file", "mine");
    assert!(scan(&dir.path().join("file")).is_err());
    assert_eq!(names(dir.path()), ["file"]);
}

#[cfg(unix)]
#[test]
fn a_link_in_the_folders_place_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let (real, link) = (dir.path().join("real"), dir.path().join("link"));
    fs::create_dir(&real).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    assert!(scan(&link).is_err());
}

#[test]
fn a_running_keepers_entry_is_skipped_and_offered_once_it_is_gone() {
    let dir = tempfile::tempdir().unwrap();
    let keeper = Keeper::new(Some(dir.path().to_path_buf()));
    let start = SystemTime::now() - Duration::from_secs(2);
    copied(&keeper, board("one"), named("x.board"));
    assert!(scan(dir.path()).unwrap().is_empty(), "offered a live entry");
    drop(keeper);
    let all = found(dir.path(), 1);
    assert_eq!(all[0].name(), Some("x.board"));
    assert_eq!(all[0].file(), only_copy(dir.path()));
    let time = all[0].time().unwrap();
    assert!(start < time && time <= SystemTime::now(), "{time:?}");
    assert!(!all[0].is_newer());
    assert!(scan(dir.path()).unwrap().is_empty(), "offered twice");
}

#[test]
fn entries_come_newest_first_and_other_files_are_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    for (nonce, label, time) in [("a", "old", 1), ("b", "new", 3), ("c", "mid", 2)] {
        put(
            dir.path(),
            &format!("{}.board", nonce.repeat(16)),
            &text(label, time),
        );
    }
    let others = [
        "mine.board",
        "0123456789ABCDEF.board",
        ".mine.board.abcdefgh.tmp",
        "x.lock",
    ];
    for other in others {
        put(dir.path(), other, "mine");
        age(&dir.path().join(other), HOUR);
    }
    let all = found(dir.path(), 3);
    let order: Vec<_> = all.iter().map(|f| f.name().unwrap()).collect();
    assert_eq!(order, ["new.board", "mid.board", "old.board"]);
    for other in others {
        assert!(dir.path().join(other).exists(), "{other} is gone");
    }
}

#[test]
fn a_copy_without_a_lock_file_gets_one_and_is_offered() {
    let dir = tempfile::tempdir().unwrap();
    put(dir.path(), &format!("{NONCE}.board"), &text("one", 1));
    let all = found(dir.path(), 1);
    assert_eq!(
        names(dir.path()),
        [format!("{NONCE}.board"), format!("{NONCE}.lock")]
    );
    assert!(
        scan(dir.path()).unwrap().is_empty(),
        "the new lock is not held"
    );
    drop(all);
}

#[test]
fn a_lone_lock_file_goes_once_it_is_a_minute_old() {
    let dir = tempfile::tempdir().unwrap();
    let lock = format!("{NONCE}.lock");
    put(dir.path(), &lock, "");
    assert!(scan(dir.path()).unwrap().is_empty());
    assert_eq!(
        names(dir.path()),
        std::slice::from_ref(&lock),
        "a young lock went"
    );
    age(&dir.path().join(&lock), Duration::from_secs(120));
    crate::util::until("the old lock goes", || {
        assert!(scan(dir.path()).unwrap().is_empty());
        names(dir.path()).is_empty()
    });
}

#[test]
fn a_later_line_or_header_makes_an_entry_newer() {
    let v1 = write(&board("one")).unwrap();
    let later_line = format!("{v1}// placemat-recovery {{\"version\":2,\"name\":\"n\"}}\n");
    let later_board = copy_text(&newer_board(&v1), "n", 1);
    for newer in [later_line, later_board] {
        let dir = tempfile::tempdir().unwrap();
        put(dir.path(), &format!("{NONCE}.board"), &newer);
        let all = found(dir.path(), 1);
        assert!(all[0].is_newer(), "{newer}");
        assert_eq!(all[0].name(), Some("n"));
    }
}

#[test]
fn a_copy_without_its_line_is_offered_without_a_name() {
    let dir = tempfile::tempdir().unwrap();
    for text in [write(&board("one")).unwrap(), "not a board".to_owned()] {
        put(dir.path(), &format!("{NONCE}.board"), &text);
        let all = found(dir.path(), 1);
        assert_eq!((all[0].name(), all[0].time()), (None, None), "{text}");
        assert!(!all[0].is_newer(), "{text}");
    }
}

#[test]
fn discard_removes_the_entry_and_nothing_else() {
    let dir = tempfile::tempdir().unwrap();
    put(dir.path(), "mine", "mine");
    put(dir.path(), &format!("{NONCE}.board"), &text("one", 1));
    let all = found(dir.path(), 1);
    all[0].discard().unwrap();
    assert_eq!(names(dir.path()), ["mine"]);
}

#[test]
fn a_failed_discard_keeps_the_entry_and_its_lock_for_another_try() {
    let dir = tempfile::tempdir().unwrap();
    let copy = dir.path().join(format!("{NONCE}.board"));
    fs::write(&copy, text("one", 1)).unwrap();
    let entry = found(dir.path(), 1).remove(0);
    fs::remove_file(&copy).unwrap();
    fs::create_dir(&copy).unwrap();
    assert!(entry.discard().is_err(), "removed a folder");
    assert!(copy.with_extension("lock").is_file(), "let go of its lock");
    fs::remove_dir(&copy).unwrap();
    entry.discard().unwrap();
    assert!(names(dir.path()).is_empty(), "{:?}", names(dir.path()));
}

// The offer says nothing of a file that could not be read, so the user cannot have meant it.
#[cfg(unix)]
#[test]
fn discard_leaves_a_file_the_scan_could_not_read_for_the_next_one() {
    for copy_is_unread in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let copy = dir.path().join(format!("{NONCE}.board"));
        fs::write(&copy, text("copy", 1)).unwrap();
        age(&copy, HOUR);
        let temp = leave_temp(dir.path(), NONCE, &text("temp", 2));
        let (unread, read, left) = if copy_is_unread {
            (&copy, &temp, text("copy", 1))
        } else {
            (&temp, &copy, text("temp", 2))
        };
        let entry = with_mode(unread, 0o000, || found(dir.path(), 1).remove(0));
        assert_eq!(entry.file(), read, "(running as root defeats this test)");
        entry.discard().unwrap();
        assert!(!read.exists(), "the offered file stayed");
        let kept = fs::read_to_string(unread).ok();
        assert_eq!(kept.as_ref(), Some(&left), "copy unread {copy_is_unread}");
        assert!(scan(dir.path()).unwrap().is_empty(), "let go of its lock");
        drop(entry);

        let next = found(dir.path(), 1).remove(0);
        assert_eq!(fs::read_to_string(next.file()).unwrap(), left);
        next.discard().unwrap();
        assert!(names(dir.path()).is_empty(), "{:?}", names(dir.path()));
    }
}

#[test]
fn discard_removes_every_file_the_scan_read() {
    let dir = tempfile::tempdir().unwrap();
    put(dir.path(), &format!("{NONCE}.board"), "not a board");
    leave_temp(dir.path(), NONCE, "cut");
    leave_temp(dir.path(), NONCE, &write(&board("half")).unwrap());
    let entry = found(dir.path(), 1).remove(0);
    assert_eq!(names(dir.path()).len(), 4, "settled");
    entry.discard().unwrap();
    assert!(names(dir.path()).is_empty(), "{:?}", names(dir.path()));
}

// A lock file deleted by hand lets another window take an entry this one has already offered.
#[test]
fn an_entry_another_scan_took_is_left_to_it() {
    let dir = tempfile::tempdir().unwrap();
    let copy = dir.path().join(format!("{NONCE}.board"));
    fs::write(&copy, text("one", 1)).unwrap();
    let ours = found(dir.path(), 1).remove(0);
    // The wait gives the other lock file another time, which tells the two apart on Windows.
    std::thread::sleep(Duration::from_millis(50));
    fs::remove_file(copy.with_extension("lock")).unwrap();
    let theirs = found(dir.path(), 1).remove(0);
    ours.discard().unwrap();
    assert_eq!(fs::read_to_string(&copy).unwrap(), text("one", 1));
    assert!(copy.with_extension("lock").is_file(), "their lock is gone");
    theirs.discard().unwrap();
    assert!(names(dir.path()).is_empty(), "{:?}", names(dir.path()));
}

// A later version may allow bigger boards: such a copy is not a damaged one.
#[test]
fn a_copy_too_large_to_read_is_offered_and_can_still_be_newer() {
    // The two spaces are a spelling that only the loader reads.
    for (header, newer) in [
        (" version=1", false),
        (" version=2", true),
        ("  version=2", true),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let copy = dir.path().join(format!("{NONCE}.board"));
        fs::write(&copy, format!("placemat-board{header}\n")).unwrap();
        let file = fs::File::options().write(true).open(&copy).unwrap();
        file.set_len(17 << 20).unwrap();
        let all = found(dir.path(), 1);
        assert_eq!(
            (all[0].name(), all[0].is_newer()),
            (None, newer),
            "{header}"
        );
    }
}

// Left out without a word, the work in it would seem lost.
#[cfg(unix)]
#[test]
fn a_lock_file_that_cannot_be_opened_is_an_error_and_every_entry_stays() {
    let dir = tempfile::tempdir().unwrap();
    // The good one comes first, so its lock is already taken when the scan fails.
    let (good, bad) = ("0".repeat(16), "1".repeat(16));
    for (nonce, time) in [(&good, 1), (&bad, 2)] {
        put(dir.path(), &format!("{nonce}.board"), &text(nonce, time));
        put(dir.path(), &format!("{nonce}.lock"), "");
    }
    let before = names(dir.path());
    let lock = dir.path().join(format!("{bad}.lock"));
    let failed = with_mode(&lock, 0o000, || scan(dir.path()).map(|all| all.len()));
    assert!(
        failed.is_err(),
        "{failed:?} (running as root defeats this test)"
    );
    assert_eq!(names(dir.path()), before);
    let all = found(dir.path(), 2);
    let order: Vec<_> = all.iter().map(|f| f.name().unwrap()).collect();
    assert_eq!(order, [format!("{bad}.board"), format!("{good}.board")]);
}

// An owner removes its lock file last, so a lone one has nothing to report.
#[cfg(unix)]
#[test]
fn a_lock_file_that_cannot_be_opened_is_passed_over_only_when_it_is_alone() {
    let dir = tempfile::tempdir().unwrap();
    // The lone one comes first, so the scan has to go on past it.
    let (lone, good) = ("0".repeat(16), "1".repeat(16));
    let lock = dir.path().join(format!("{lone}.lock"));
    fs::write(&lock, "").unwrap();
    put(dir.path(), &format!("{good}.board"), &text("good", 1));
    let all = with_mode(&lock, 0o000, || {
        assert!(
            fs::File::open(&lock).is_err(),
            "running as root defeats this test"
        );
        found(dir.path(), 1)
    });
    assert_eq!(all[0].name(), Some("good.board"));
    assert!(lock.is_file(), "the lock file is gone");
    drop(all);

    leave_temp(dir.path(), &lone, &text("temp", 2));
    let before = names(dir.path());
    let failed = with_mode(&lock, 0o000, || scan(dir.path()).map(|all| all.len()));
    assert!(failed.is_err(), "{failed:?}");
    assert_eq!(names(dir.path()), before);
}

/// Makes the lock file `lock` and leaves it as a delete under way does, still listed but refusing
/// every open, until the handle given back is dropped.
#[cfg(windows)]
fn half_deleted(lock: &Path) -> fs::File {
    use std::os::windows::fs::OpenOptionsExt as _;
    const DELETE: u32 = 0x0001_0000;
    const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
    const ERROR_ACCESS_DENIED: i32 = 5;
    let held = fs::File::create_new(lock).unwrap();
    let deleter = fs::File::options()
        .access_mode(DELETE)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
        .open(lock)
        .unwrap();
    drop(deleter);
    // Without this the tests could pass and never meet such a file.
    let refused = fs::File::open(lock).map_err(|e| e.raw_os_error());
    assert!(
        matches!(refused, Err(Some(ERROR_ACCESS_DENIED))),
        "not refused: {refused:?}"
    );
    let name = lock.file_name().unwrap().to_str().unwrap().to_owned();
    let listed = names(lock.parent().unwrap());
    assert!(listed.contains(&name), "not listed: {listed:?}");
    held
}

#[cfg(windows)]
#[test]
fn a_lone_lock_file_being_deleted_does_not_fail_the_scan() {
    let dir = tempfile::tempdir().unwrap();
    // The lone one comes first, so the scan has to go on past it.
    let (lone, good) = ("0".repeat(16), "1".repeat(16));
    put(dir.path(), &format!("{good}.board"), &text("good", 1));
    let held = half_deleted(&dir.path().join(format!("{lone}.lock")));
    let all = found(dir.path(), 1);
    assert_eq!(all[0].name(), Some("good.board"));
    drop(held);
}

#[cfg(windows)]
#[test]
fn a_lock_file_being_deleted_beside_a_copy_is_an_error_and_the_copy_stays() {
    let dir = tempfile::tempdir().unwrap();
    put(dir.path(), &format!("{NONCE}.board"), &text("one", 1));
    let lock = format!("{NONCE}.lock");
    let held = half_deleted(&dir.path().join(&lock));
    let before = names(dir.path());
    let failed = scan(dir.path()).map(|all| all.len());
    assert!(failed.is_err(), "{failed:?}");
    assert_eq!(names(dir.path()), before);
    drop(held);
    crate::util::until("the lock file goes", || !names(dir.path()).contains(&lock));
    let all = found(dir.path(), 1);
    assert_eq!(all[0].name(), Some("one.board"));
}

#[cfg(unix)]
#[test]
fn a_lock_file_that_cannot_be_made_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    put(dir.path(), &format!("{NONCE}.board"), &text("one", 1));
    let failed = with_mode(dir.path(), 0o500, || scan(dir.path()).map(|all| all.len()));
    assert!(
        failed.is_err(),
        "{failed:?} (running as root defeats this test)"
    );
    assert_eq!(names(dir.path()), [format!("{NONCE}.board")]);
    assert_eq!(found(dir.path(), 1).len(), 1);
}
