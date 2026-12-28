//! `Found::restore`: giving a copy back, with its file when that is unchanged.

use std::fs;
use std::path::Path;

use placemat_core::board::{
    Access, Board, DiskCheck, LIMITS, LoadError, OpenError, check, save, write,
};
use placemat_core::recovery::{Found, Keeper, Origin};

use crate::board_util::newer_board;
use crate::util::{NONCE, board, copied, copy_text, found, from_file, named, names};

/// Leaves a copy of `edited` as a run that ended would, and finds it again.
fn left(folder: &Path, edited: &str, origin: Origin) -> Found {
    let keeper = Keeper::new(Some(folder.to_path_buf()));
    copied(&keeper, board(edited), origin);
    drop(keeper);
    found(folder, 1).remove(0)
}

/// An entry whose copy is `text`.
fn made(folder: &Path, text: &str) -> Found {
    fs::write(folder.join(format!("{NONCE}.board")), text).unwrap();
    found(folder, 1).remove(0)
}

#[test]
fn an_unchanged_original_comes_back_with_the_board_every_time() {
    let dir = tempfile::tempdir().unwrap();
    // Every character a file name may hold here that a comment or JSON would trip over.
    let name = if cfg!(windows) {
        "a\u{2028}é.board"
    } else {
        "a\n\"\\ *\u{2028}\u{202e}é.board"
    };
    let path = dir.path().join(name);
    let base = save(&path, &board("saved")).unwrap().disk;
    let entry = left(&dir.path().join("r"), "edited", from_file(&path, &base));
    let kept = || {
        (
            names(&dir.path().join("r")),
            fs::read(entry.file()).unwrap(),
        )
    };
    let before = kept();
    for _ in 0..2 {
        let back = entry.restore().unwrap();
        assert_eq!(back.loaded.board, board("edited"));
        assert_eq!(
            (back.loaded.access, back.loaded.warnings),
            (Access::ReadWrite, vec![])
        );
        assert_eq!(back.name.as_deref(), Some(name));
        let (file, stamp) = back.file.unwrap();
        assert_eq!((file, stamp.sha256()), (path.clone(), base.sha256()));
        // Until the board is saved, the copy is still the only one.
        assert!(kept() == before, "restoring changed the recovery folder");
    }
}

#[test]
fn a_changed_missing_or_replaced_original_is_not_given_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    let base = save(&path, &board("saved")).unwrap().disk;
    let entry = left(&dir.path().join("r"), "edited", from_file(&path, &base));
    let gone = |what: &str| {
        let back = entry.restore().unwrap();
        assert_eq!(back.loaded.board, board("edited"), "{what}");
        assert_eq!(
            (back.name.as_deref(), back.file),
            (Some("x.board"), None),
            "{what}"
        );
    };
    save(&path, &board("other")).unwrap();
    gone("changed");
    fs::remove_file(&path).unwrap();
    gone("missing");
    fs::create_dir(&path).unwrap();
    gone("a folder");
}

// Saved through the link, the board would replace a file nobody chose.
#[cfg(unix)]
#[test]
fn a_link_that_now_leads_to_another_file_with_the_same_bytes_is_not_given_back() {
    let dir = tempfile::tempdir().unwrap();
    let [chosen, other, link] =
        ["chosen.board", "other.board", "link.board"].map(|name| dir.path().join(name));
    save(&chosen, &board("saved")).unwrap();
    fs::copy(&chosen, &other).unwrap();
    let lead_to = |file: &Path| {
        let _ = fs::remove_file(&link);
        std::os::unix::fs::symlink(file, &link).unwrap();
    };
    lead_to(&chosen);
    let base = save(&link, &board("saved")).unwrap().disk;
    let entry = left(&dir.path().join("r"), "edited", from_file(&link, &base));
    let file = || entry.restore().unwrap().file.map(|(path, _)| path);
    assert_eq!(file().as_ref(), Some(&link));
    lead_to(&other);
    let back = entry.restore().unwrap();
    assert_eq!(back.loaded.board, board("edited"));
    assert_eq!(
        (back.name.as_deref(), back.file),
        (Some("link.board"), None)
    );
    lead_to(&chosen);
    assert_eq!(file().as_ref(), Some(&link), "led back");
}

// "Keep my changes" accepts what a moved link leads to, and that is no choice to write there.
#[test]
fn a_chosen_file_other_than_the_accepted_one_is_not_given_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    let accepted = save(&path, &board("saved")).unwrap().disk;
    let chosen = accepted.target().with_file_name("chosen.board");
    fs::copy(&path, &chosen).unwrap();
    let origin = Origin::of_file(path, chosen, accepted);
    let back = left(&dir.path().join("r"), "edited", origin)
        .restore()
        .unwrap();
    assert_eq!(back.loaded.board, board("edited"));
    assert_eq!((back.name.as_deref(), back.file), (Some("x.board"), None));
}

// A line edited by hand or by a build that wrote none: nothing says which file was chosen.
#[test]
fn a_line_without_a_target_gives_the_board_back_untitled() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    let base = save(&path, &board("saved")).unwrap().disk;
    let folder = dir.path().join("r");
    let entry = left(&folder, "edited", from_file(&path, &base));
    assert!(entry.restore().unwrap().file.is_some(), "with it");
    let copy = entry.file().to_path_buf();
    drop(entry);
    let text = fs::read_to_string(&copy).unwrap();
    let from = text.rfind("\"target\":").unwrap();
    let to = text.rfind("\"base\":").unwrap();
    fs::write(&copy, format!("{}{}", &text[..from], &text[to..])).unwrap();
    let back = found(&folder, 1).remove(0).restore().unwrap();
    assert_eq!(back.loaded.board, board("edited"));
    assert_eq!((back.name.as_deref(), back.file), (Some("x.board"), None));
}

#[test]
fn a_board_without_a_file_comes_back_untitled() {
    let dir = tempfile::tempdir().unwrap();
    let back = left(dir.path(), "edited", named("was.board"))
        .restore()
        .unwrap();
    assert_eq!((back.name.as_deref(), back.file), (Some("was.board"), None));
}

#[test]
fn a_copy_saved_by_hand_comes_back_untitled() {
    let dir = tempfile::tempdir().unwrap();
    let entry = made(dir.path(), &write(&board("by hand")).unwrap());
    assert_eq!((entry.name(), entry.time()), (None, None));
    let back = entry.restore().unwrap();
    assert_eq!(back.loaded.board, board("by hand"));
    assert_eq!((back.name, back.file), (None, None));
}

#[test]
fn anything_newer_is_refused_even_when_it_can_be_read() {
    let v1 = write(&board("one")).unwrap();
    let texts = [
        copy_text(&newer_board(&v1), "n", 1),
        format!("{v1}// placemat-recovery {{\"version\":2}}\n"),
        // The header is one the frozen check does not know, but the board loads read-only.
        copy_text(
            &newer_board(&v1).replacen("placemat-board ", "placemat-board  ", 1),
            "n",
            1,
        ),
    ];
    for text in texts {
        let dir = tempfile::tempdir().unwrap();
        let got = made(dir.path(), &text).restore();
        assert!(
            matches!(got, Err(OpenError::Load(LoadError::Newer { found: 2 }))),
            "{got:?}"
        );
    }
}

#[test]
fn a_damaged_copy_is_an_error_and_stays() {
    let dir = tempfile::tempdir().unwrap();
    let entry = made(dir.path(), &copy_text("not a board\n", "x.board", 1));
    assert_eq!(entry.name(), Some("x.board"));
    assert!(entry.restore().is_err());
    assert!(entry.file().exists(), "the damaged copy went");
}

// The board's reader ends a comment at each of these, but no line of the copy ends there.
#[test]
fn elements_behind_an_odd_line_break_come_back() {
    let header = write(&Board::new()).unwrap();
    let whole = write(&board("behind")).unwrap();
    let elements = whole.strip_prefix(header.trim_end()).unwrap().trim();
    for end in ["\r", "\u{b}", "\u{c}", "\u{85}", "\u{2028}"] {
        let dir = tempfile::tempdir().unwrap();
        let last = copy_text("", "x.board", 1);
        let elements = elements.replace('\n', end);
        let text = format!("{header}{}{end}{elements}\n", last.trim_end());
        let back = made(dir.path(), &text).restore().unwrap();
        assert_eq!(back.loaded.board, board("behind"), "{end:?}");
    }
}

#[test]
fn the_last_line_does_not_count_towards_the_boards_size() {
    let dir = tempfile::tempdir().unwrap();
    let mut text = write(&Board::new()).unwrap();
    text.push_str("//");
    text.push_str(&"x".repeat(LIMITS.hard_bytes - text.len() - 1));
    text.push('\n');
    assert_eq!(text.len(), LIMITS.hard_bytes);
    let back = made(dir.path(), &copy_text(&text, "x.board", 1)).restore();
    assert_eq!(back.unwrap().name.as_deref(), Some("x.board"));
}

// Only its first bytes are hashed, so a change past them would go unseen.
#[test]
fn an_original_over_the_size_limit_is_not_given_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    let small = save(&path, &board("saved")).unwrap().disk;
    let size = LIMITS.hard_bytes + 2;
    fs::write(&path, vec![b'x'; size]).unwrap();
    let DiskCheck::Changed(base) = check(&path, &small).unwrap() else {
        panic!("the file did not change");
    };
    let origin = from_file(&path, &base);
    let entry = left(&dir.path().join("r"), "edited", origin);
    let mut bytes = vec![b'x'; size];
    bytes[size - 1] = b'y';
    fs::write(&path, bytes).unwrap();
    let back = entry.restore().unwrap();
    assert_eq!((back.name.as_deref(), back.file), (Some("x.board"), None));
}

// Saved there, the board could go with the offer when that is discarded.
#[test]
fn an_original_in_the_recovery_folder_is_not_given_back() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("r");
    fs::create_dir(&folder).unwrap();
    let inside = folder.join("mine.board");
    let base = save(&inside, &board("saved")).unwrap().disk;
    #[cfg(unix)]
    let link = dir.path().join("link.board");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&inside, &link).unwrap();
    let paths = [
        inside.clone(),
        folder.join("../r/mine.board"),
        #[cfg(unix)]
        link,
    ];
    for path in paths {
        let entry = left(&folder, "edited", from_file(&path, &base));
        let back = entry.restore().unwrap();
        assert_eq!(back.loaded.board, board("edited"), "{path:?}");
        assert_eq!(back.file, None, "{path:?}");
        entry.discard().unwrap();
    }
}

#[cfg(unix)]
#[test]
fn an_original_that_cannot_be_read_is_not_given_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    let base = save(&path, &board("saved")).unwrap().disk;
    let origin = from_file(&path, &base);
    let entry = left(&dir.path().join("r"), "edited", origin);
    let back = crate::util::with_mode(&path, 0o000, || entry.restore()).unwrap();
    assert_eq!(back.loaded.board, board("edited"));
    assert_eq!(back.file, None, "(running as root defeats this test)");
}
