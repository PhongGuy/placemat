//! `Found::restore`: giving a copy back, with its file when that is unchanged.

use std::fs;
use std::path::Path;

use placemat_core::board::{Access, LoadError, OpenError, save, write};
use placemat_core::recovery::{Found, Keeper, Origin};

use crate::board_util::newer_board;
use crate::util::{NONCE, board, copied, copy_text, found, named, names};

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
    let entry = left(
        &dir.path().join("r"),
        "edited",
        Origin::of_file(path.clone(), base.clone()),
    );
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
    let entry = left(
        &dir.path().join("r"),
        "edited",
        Origin::of_file(path.clone(), base),
    );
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
