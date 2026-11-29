//! Saving writes canonical bytes atomically over the opened file.

use std::fs;

use placemat_core::board::{SaveError, load, save, write};

use crate::util::rect;

fn board() -> placemat_core::board::Board {
    let mut b = placemat_core::board::Board::new();
    b.insert(rect("a", 0, 0)).unwrap();
    b
}

fn names(dir: &std::path::Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into())
        .collect();
    v.sort();
    v
}

#[test]
fn save_writes_the_canonical_text() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    fs::write(&path, "placemat-board version=0\n").unwrap();
    save(&path, &board()).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), write(&board()).unwrap());
    assert_eq!(names(dir.path()), ["x.board"]);
}

#[test]
fn a_missing_target_is_not_created() {
    let dir = tempfile::tempdir().unwrap();
    let r = save(&dir.path().join("none.board"), &board());
    assert!(matches!(r, Err(SaveError::Io(ref e)) if e.kind() == std::io::ErrorKind::NotFound));
    assert!(names(dir.path()).is_empty());
}

#[test]
fn a_read_only_board_is_refused_and_the_file_kept() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    let newer = write(&board())
        .unwrap()
        .replacen("version=0", "version=1", 1);
    fs::write(&path, &newer).unwrap();
    let loaded = load(newer.as_bytes()).unwrap();
    assert!(matches!(
        save(&path, &loaded.board),
        Err(SaveError::Write(_))
    ));
    assert_eq!(fs::read_to_string(&path).unwrap(), newer);
    assert_eq!(names(dir.path()), ["x.board"]);
}

#[cfg(unix)]
#[test]
fn saving_through_a_symlink_updates_the_target_and_keeps_the_link() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("real.board");
    let link = dir.path().join("link.board");
    fs::write(&target, "placemat-board version=0\n").unwrap();
    std::os::unix::fs::symlink(&target, &link).unwrap();
    save(&link, &board()).unwrap();
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        fs::read_to_string(&target).unwrap(),
        write(&board()).unwrap()
    );
    assert_eq!(names(dir.path()), ["link.board", "real.board"]);
}

#[cfg(unix)]
#[test]
fn saving_keeps_the_file_mode() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    fs::write(&path, "placemat-board version=0\n").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    save(&path, &board()).unwrap();
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o640
    );
}

#[cfg(unix)]
#[test]
fn a_failed_save_leaves_the_original_and_no_temp_file() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    fs::write(&path, "placemat-board version=0\n").unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o500)).unwrap();
    let r = save(&path, &board());
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    assert!(
        matches!(r, Err(SaveError::Io(_))),
        "{r:?} (running as root defeats this test)"
    );
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "placemat-board version=0\n"
    );
    assert_eq!(names(dir.path()), ["x.board"]);
}
