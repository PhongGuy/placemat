//! `scan` over temp files: what a write that was cut short left behind.

use std::fs;
use std::path::Path;
use std::time::Duration;

use placemat_core::board::{LoadError, OpenError, load, write};

use crate::board_util::newer_board;
#[cfg(unix)]
use crate::util::with_mode;
use crate::util::{NONCE, age, board, copy_text, found, leave_temp, names};

const HOUR: Duration = Duration::from_secs(3600);

/// A finished copy of a board labelled `label`, made `time` seconds in.
fn text(label: &str, time: u64) -> String {
    copy_text(
        &write(&board(label)).unwrap(),
        &format!("{label}.board"),
        time,
    )
}

/// Makes `text` the copy of the entry in `folder`.
fn put(folder: &Path, text: &str) {
    fs::write(folder.join(format!("{NONCE}.board")), text).unwrap();
}

/// The two names a settled entry has.
fn settled() -> [String; 2] {
    [format!("{NONCE}.board"), format!("{NONCE}.lock")]
}

#[test]
fn a_finished_temp_file_alone_becomes_the_copy() {
    let dir = tempfile::tempdir().unwrap();
    leave_temp(dir.path(), NONCE, &text("late", 2));
    let all = found(dir.path(), 1);
    assert_eq!(all[0].name(), Some("late.board"));
    assert_eq!(all[0].file(), dir.path().join(format!("{NONCE}.board")));
    assert_eq!(names(dir.path()), settled());
}

#[test]
fn a_finished_temp_file_replaces_an_older_copy_but_not_a_later_one() {
    for (temp_is_later, want) in [(true, "temp.board"), (false, "copy.board")] {
        let dir = tempfile::tempdir().unwrap();
        let copy = dir.path().join(format!("{NONCE}.board"));
        fs::write(&copy, text("copy", 1)).unwrap();
        let temp = leave_temp(dir.path(), NONCE, &text("temp", 1));
        age(if temp_is_later { &copy } else { &temp }, HOUR);
        let all = found(dir.path(), 1);
        assert_eq!(all[0].name(), Some(want));
        assert_eq!(fs::read_to_string(&copy).unwrap(), text(&want[..4], 1));
        assert_eq!(names(dir.path()).len(), 2, "{:?}", names(dir.path()));
    }
}

/// Ways a write can be cut short: in the last line, before it, and inside the board.
fn cuts() -> [String; 3] {
    let whole = text("temp", 2);
    let board = write(&board("temp")).unwrap();
    [
        whole[..whole.len() - 5].to_owned(),
        board.clone(),
        board[..board.len() / 2].to_owned(),
    ]
}

#[test]
fn a_cut_short_temp_file_alone_is_kept_and_offered() {
    for cut in cuts() {
        let dir = tempfile::tempdir().unwrap();
        let temp = leave_temp(dir.path(), NONCE, &cut);
        let all = found(dir.path(), 1);
        assert_eq!((all[0].file(), all[0].name()), (temp.as_path(), None));
        assert_eq!(all[0].time(), None);
        assert_eq!(fs::read_to_string(&temp).unwrap(), cut);
    }
}

#[test]
fn a_cut_short_temp_file_beside_a_copy_is_removed() {
    for cut in cuts() {
        let dir = tempfile::tempdir().unwrap();
        put(dir.path(), &text("copy", 1));
        leave_temp(dir.path(), NONCE, &cut);
        let all = found(dir.path(), 1);
        assert_eq!(all[0].name(), Some("copy.board"));
        assert_eq!(names(dir.path()), settled());
    }
}

// The copy is damaged, so the older finished temp file may be all that is left of the work.
#[test]
fn a_temp_file_beside_a_copy_that_does_not_load_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    put(dir.path(), "not a board");
    let temp = leave_temp(dir.path(), NONCE, &text("temp", 1));
    age(&temp, HOUR);
    let all = found(dir.path(), 1);
    assert_eq!(all.len(), 1);
    assert_eq!(fs::read_to_string(&temp).unwrap(), text("temp", 1));
}

#[test]
fn a_newer_entry_is_offered_as_newer_and_its_temp_files_stay() {
    let v1 = write(&board("one")).unwrap();
    let later_line = format!("{v1}// placemat-recovery {{\"version\":2,\"name\":\"n\"}}\n");
    let later_board = copy_text(&newer_board(&v1), "n", 1);
    for newer in [later_line, later_board] {
        let dir = tempfile::tempdir().unwrap();
        put(dir.path(), &newer);
        let temp = leave_temp(dir.path(), NONCE, "cut");
        let all = found(dir.path(), 1);
        assert!(all[0].is_newer(), "{newer}");
        assert_eq!(all[0].name(), Some("n"));
        assert!(temp.exists(), "a newer entry's temp file went");
        drop(all);

        // The newer build was cut short over a copy this build could read.
        put(dir.path(), &text("one", 1));
        fs::write(&temp, &newer).unwrap();
        let all = found(dir.path(), 1);
        assert!(all[0].is_newer(), "temp file: {newer}");
        assert!(temp.exists(), "a newer temp file went");
    }
}

// Cut between two elements the rest still loads, but it is not the whole board.
#[test]
fn a_cut_short_temp_file_is_never_restored() {
    let dir = tempfile::tempdir().unwrap();
    leave_temp(dir.path(), NONCE, &write(&board("half")).unwrap());
    let entry = found(dir.path(), 1).remove(0);
    let got = entry.restore();
    assert!(matches!(got, Err(OpenError::Io(_))), "{got:?}");
    entry.discard().unwrap();
    assert!(names(dir.path()).is_empty(), "{:?}", names(dir.path()));
}

/// Gives both files one modified time, as two writes within a clock tick have.
fn same_time(a: &Path, b: &Path) {
    let time = fs::metadata(a).unwrap().modified().unwrap();
    let file = fs::File::options().write(true).open(b).unwrap();
    file.set_modified(time).unwrap();
}

#[test]
fn within_one_clock_tick_the_later_line_wins_and_then_the_temp_file() {
    for (copy_time, temp_time, want) in [(1, 2, "temp"), (1, 1, "temp"), (2, 1, "copy")] {
        let dir = tempfile::tempdir().unwrap();
        put(dir.path(), &text("copy", copy_time));
        let temp = leave_temp(dir.path(), NONCE, &text("temp", temp_time));
        same_time(&dir.path().join(format!("{NONCE}.board")), &temp);
        let all = found(dir.path(), 1);
        let back = all[0].restore().unwrap();
        assert_eq!(back.loaded.board, board(want), "{copy_time} {temp_time}");
        assert_eq!(names(dir.path()), settled());
    }
}

#[test]
fn the_latest_finished_temp_file_wins_over_older_and_cut_short_ones() {
    let dir = tempfile::tempdir().unwrap();
    for (label, hours) in [("older", 3), ("latest", 2), ("oldest", 4)] {
        let temp = leave_temp(dir.path(), NONCE, &text(label, 1));
        age(&temp, HOUR * hours);
    }
    leave_temp(dir.path(), NONCE, &cuts()[2]);
    let all = found(dir.path(), 1);
    assert_eq!(all[0].restore().unwrap().loaded.board, board("latest"));
    assert_eq!(names(dir.path()), settled());
}

#[test]
fn the_newest_of_several_cut_short_temp_files_is_offered_and_all_stay() {
    let dir = tempfile::tempdir().unwrap();
    let old = leave_temp(dir.path(), NONCE, &cuts()[1]);
    age(&old, HOUR);
    let new = leave_temp(dir.path(), NONCE, &cuts()[2]);
    let all = found(dir.path(), 1);
    assert_eq!(all[0].file(), new);
    assert!(old.exists(), "the older one went");
}

// Restored and saved, the copy would be discarded and the newer work with it.
#[test]
fn a_copy_beside_a_newer_temp_file_is_not_restored() {
    let v1 = write(&board("late")).unwrap();
    let newer = copy_text(&newer_board(&v1), "n", 2);
    // The second header is one only the loader knows.
    let odd = newer.replacen("placemat-board ", "placemat-board  ", 1);
    for newer in [newer, odd] {
        for with_copy in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            if with_copy {
                put(dir.path(), &text("one", 1));
            }
            let temp = leave_temp(dir.path(), NONCE, &newer);
            let all = found(dir.path(), 1);
            assert!(all[0].is_newer(), "{newer}");
            assert_eq!(
                all[0].name(),
                Some(if with_copy { "one.board" } else { "n" })
            );
            let got = all[0].restore();
            assert!(
                matches!(got, Err(OpenError::Load(LoadError::Newer { found: 2 }))),
                "{got:?}"
            );
            assert_eq!(fs::read_to_string(&temp).unwrap(), newer);
        }
    }
}

/// Scans an entry with a copy this build can read and a file of a newer Placemat it cannot load,
/// the later of the two in a temp file. Both must stay as they are.
fn newer_file_stays(newer_is_copy: bool) {
    for rest in ["hologram {{", "}", "rect \"a\""] {
        // The loader reads this header, unlike the check that looks for the one Placemat writes.
        let newer = copy_text(&format!("placemat-board  version=2\n{rest}\n"), "n", 1);
        let got = load(newer.as_bytes());
        assert!(
            matches!(&got, Err(e) if !matches!(e, LoadError::Newer { .. })),
            "{got:?}"
        );
        let ours = text("ours", 2);
        let files = if newer_is_copy {
            [newer, ours]
        } else {
            [ours, newer]
        };
        let dir = tempfile::tempdir().unwrap();
        let copy = dir.path().join(format!("{NONCE}.board"));
        put(dir.path(), &files[0]);
        age(&copy, HOUR);
        let temp = leave_temp(dir.path(), NONCE, &files[1]);
        let all = found(dir.path(), 1);
        let after = [&copy, &temp].map(|file| fs::read_to_string(file).unwrap_or_default());
        assert_eq!(after, files, "{rest}");
        assert!(all[0].is_newer(), "{rest}");
    }
}

#[test]
fn a_newer_temp_file_this_build_cannot_load_is_not_removed() {
    newer_file_stays(false);
}

#[test]
fn a_newer_copy_this_build_cannot_load_is_not_replaced() {
    newer_file_stays(true);
}

// What cannot be read now may be read later, and may be the best there is.
#[cfg(unix)]
#[test]
fn a_file_that_cannot_be_read_is_neither_removed_nor_replaced() {
    let dir = tempfile::tempdir().unwrap();
    put(dir.path(), &text("copy", 1));
    let copy = dir.path().join(format!("{NONCE}.board"));
    let temp = leave_temp(dir.path(), NONCE, &text("temp", 2));
    age(&copy, HOUR);
    with_mode(&temp, 0o000, || {
        let all = found(dir.path(), 1);
        assert_eq!(all[0].name(), Some("copy.board"), "(root defeats this)");
        assert!(temp.exists(), "the temp file went");
    });
    with_mode(&copy, 0o000, || {
        let all = found(dir.path(), 1);
        assert_eq!(
            (all[0].file(), all[0].name()),
            (temp.as_path(), Some("temp.board"))
        );
        assert_eq!(all[0].restore().unwrap().loaded.board, board("temp"));
    });
    assert_eq!(fs::read_to_string(&copy).unwrap(), text("copy", 1));
}

#[cfg(unix)]
#[test]
fn a_finished_temp_file_that_cannot_be_renamed_is_offered_as_it_is() {
    let dir = tempfile::tempdir().unwrap();
    put(dir.path(), &text("copy", 1));
    fs::write(dir.path().join(format!("{NONCE}.lock")), "").unwrap();
    let cut = leave_temp(dir.path(), NONCE, "cut");
    let temp = leave_temp(dir.path(), NONCE, &text("temp", 2));
    age(&dir.path().join(format!("{NONCE}.board")), HOUR);
    let before = names(dir.path());
    with_mode(dir.path(), 0o500, || {
        let all = found(dir.path(), 1);
        assert_eq!(all[0].file(), temp, "(running as root defeats this test)");
        assert_eq!(all[0].restore().unwrap().loaded.board, board("temp"));
    });
    assert_eq!(names(dir.path()), before);
    // The next scan ends what this one could not.
    assert_eq!(found(dir.path(), 1)[0].name(), Some("temp.board"));
    assert!(!cut.exists(), "the cut one stayed");
    assert_eq!(names(dir.path()), settled());
}

// A link's target is not the entry's own file, so it proves nothing about the work.
#[cfg(unix)]
#[test]
fn a_link_in_a_temp_files_place_never_becomes_the_copy() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("r");
    fs::create_dir(&folder).unwrap();
    let mine = dir.path().join("mine");
    fs::write(&mine, text("mine", 9)).unwrap();
    put(&folder, &text("copy", 1));
    let copy = folder.join(format!("{NONCE}.board"));
    age(&copy, HOUR);
    let temp = leave_temp(&folder, NONCE, "");
    fs::remove_file(&temp).unwrap();
    std::os::unix::fs::symlink(&mine, &temp).unwrap();
    assert_eq!(found(&folder, 1)[0].name(), Some("copy.board"));
    assert_eq!(fs::read_to_string(&copy).unwrap(), text("copy", 1));
    assert!(temp.is_symlink(), "the link went");
}
