//! `Keeper::copy` and `Keeper::status`: what a copy leaves on disk, and why one fails.

use std::fs::{self, File, TryLockError};

use placemat_core::board::{load, write};
use placemat_core::recovery::{Keeper, Origin, Status};

use crate::board_util::limits_board;
use crate::util::{board, copied, named, names, only_copy};

#[test]
fn a_new_keeper_touches_no_file() {
    let dir = tempfile::tempdir().unwrap();
    let keeper = Keeper::new(Some(dir.path().join("a/recovery")));
    assert_eq!(keeper.status(), Status::Idle);
    assert!(names(dir.path()).is_empty(), "{:?}", names(dir.path()));
}

#[test]
fn a_copy_is_the_board_and_one_last_line_beside_a_held_lock() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("a/recovery");
    let keeper = Keeper::new(Some(folder.clone()));
    assert_eq!(
        copied(&keeper, board("one"), named("x.board")),
        Status::Idle
    );
    let copy = only_copy(&folder);
    let nonce = copy.file_stem().unwrap().to_str().unwrap().to_owned();
    assert!(
        nonce.len() == 16
            && nonce
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
        "{nonce}"
    );
    assert_eq!(
        names(&folder),
        [format!("{nonce}.board"), format!("{nonce}.lock")]
    );
    let text = fs::read_to_string(&copy).unwrap();
    let last = text.strip_prefix(&write(&board("one")).unwrap()).unwrap();
    assert!(
        last.starts_with(
            r#"// placemat-recovery {"version":1,"name":"x.board","path":null,"target":null,"base":null,"time":"#
        ),
        "{last}"
    );
    assert_eq!(last.lines().count(), 1, "{last}");
    assert_eq!(load(text.as_bytes()).unwrap().board, board("one"));
    let lock = File::open(folder.join(format!("{nonce}.lock"))).unwrap();
    assert!(
        matches!(lock.try_lock(), Err(TryLockError::WouldBlock)),
        "the entry is not locked"
    );
}

#[cfg(unix)]
#[test]
fn the_folders_and_the_lock_are_private() {
    use std::os::unix::fs::PermissionsExt as _;
    let mode = |path: &std::path::Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("a/recovery");
    fs::create_dir_all(&folder).unwrap();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
    let keeper = Keeper::new(Some(folder.clone()));
    assert_eq!(
        copied(&keeper, board("one"), Origin::default()),
        Status::Idle
    );
    assert_eq!(mode(&folder), 0o700, "an open folder is closed");
    assert_eq!(mode(&only_copy(&folder).with_extension("lock")), 0o600);
    let fresh = dir.path().join("b/recovery");
    let keeper = Keeper::new(Some(fresh.clone()));
    assert_eq!(
        copied(&keeper, board("one"), Origin::default()),
        Status::Idle
    );
    assert_eq!((mode(&fresh), mode(&dir.path().join("b"))), (0o700, 0o700));
}

#[test]
fn the_next_copy_replaces_the_one_before() {
    let dir = tempfile::tempdir().unwrap();
    let keeper = Keeper::new(Some(dir.path().to_path_buf()));
    copied(&keeper, board("one"), Origin::default());
    let before = names(dir.path());
    assert_eq!(
        copied(&keeper, board("two"), Origin::default()),
        Status::Idle
    );
    assert_eq!(names(dir.path()), before);
    let text = fs::read(only_copy(dir.path())).unwrap();
    assert_eq!(load(&text).unwrap().board, board("two"));
}

#[test]
fn a_copy_is_refused_while_one_runs() {
    let dir = tempfile::tempdir().unwrap();
    let keeper = Keeper::new(Some(dir.path().to_path_buf()));
    let full = limits_board();
    assert!(
        keeper.copy(full.clone(), Origin::default()),
        "the first copy"
    );
    assert!(
        !keeper.copy(board("two"), Origin::default()),
        "a second copy"
    );
    assert_eq!(keeper.status(), Status::Working);
    crate::util::until("the copy ends", || keeper.status() != Status::Working);
    let text = fs::read(only_copy(dir.path())).unwrap();
    assert_eq!(load(&text).unwrap().board, full);
}

/// Copies with `keeper` and gives the reason it failed.
fn failure(keeper: &Keeper) -> String {
    let status = copied(keeper, board("one"), Origin::default());
    let Status::Failed(reason) = status else {
        panic!("{status:?}");
    };
    reason
}

#[test]
fn no_folder_a_file_or_a_link_in_its_place_fails_with_a_reason() {
    assert!(!failure(&Keeper::new(None)).is_empty());
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file");
    fs::write(&file, b"mine").unwrap();
    assert!(!failure(&Keeper::new(Some(file.clone()))).is_empty());
    assert_eq!(fs::read(&file).unwrap(), b"mine");
    #[cfg(unix)]
    {
        let (real, link) = (dir.path().join("real"), dir.path().join("link"));
        fs::create_dir(&real).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(!failure(&Keeper::new(Some(link))).is_empty());
        assert!(names(&real).is_empty(), "wrote through a link");
    }
}
