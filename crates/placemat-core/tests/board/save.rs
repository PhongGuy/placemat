//! Saving writes canonical bytes atomically over the opened file.

use std::fs;

use placemat_core::board::{SaveError, load, save, save_bytes, save_bytes_exact, write};

use crate::util::{newer_board, rect};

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
    fs::write(&path, "placemat-board version=1\n").unwrap();
    save(&path, &board()).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), write(&board()).unwrap());
    assert_eq!(names(dir.path()), ["x.board"]);
}

#[test]
fn a_read_only_board_is_refused_and_the_file_kept() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    let newer = newer_board(&write(&board()).unwrap());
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
    fs::write(&target, "placemat-board version=1\n").unwrap();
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
    // The second has a bit above the usual nine, which a save must not drop.
    for own in [0o640, 0o4640] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.board");
        fs::write(&path, "placemat-board version=1\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(own)).unwrap();
        save(&path, &board()).unwrap();
        let kept = fs::metadata(&path).unwrap().permissions().mode() & 0o7777;
        assert_eq!(kept, own, "{kept:o} after saving a {own:o} file");
    }
}

#[cfg(unix)]
#[test]
fn a_new_file_gets_the_mode_any_new_file_gets() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let mode = |name: &str| {
        let meta = fs::metadata(dir.path().join(name)).unwrap();
        meta.permissions().mode() & 0o7777
    };
    fs::write(dir.path().join("plain"), b"").unwrap();
    save(&dir.path().join("new.board"), &board()).unwrap();
    assert_eq!(mode("new.board"), mode("plain"));
}

#[cfg(unix)]
#[test]
fn a_failed_save_leaves_the_original_and_no_temp_file() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    fs::write(&path, "placemat-board version=1\n").unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o500)).unwrap();
    let r = save(&path, &board());
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    assert!(
        matches!(r, Err(SaveError::Io(_))),
        "{r:?} (running as root defeats this test)"
    );
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "placemat-board version=1\n"
    );
    assert_eq!(names(dir.path()), ["x.board"]);
}

#[test]
fn save_creates_a_new_file_with_the_canonical_text() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("new.board");
    let saved = save(&path, &board()).unwrap();
    let text = write(&board()).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), text);
    assert_eq!(saved.bytes, text.len());
    assert_eq!(saved.disk.target(), fs::canonicalize(&path).unwrap());
    assert_eq!(names(dir.path()), ["new.board"]);
}

#[test]
fn a_directory_is_not_a_board_file() {
    let dir = tempfile::tempdir().unwrap();
    let r = save(dir.path(), &board());
    assert!(matches!(r, Err(SaveError::NotAFile)), "{r:?}");
}

#[test]
fn a_missing_directory_fails_without_creating_it() {
    let dir = tempfile::tempdir().unwrap();
    let r = save(&dir.path().join("no/such.board"), &board());
    assert!(matches!(r, Err(SaveError::Io(_))), "{r:?}");
    assert!(names(dir.path()).is_empty());
}

#[cfg(unix)]
#[test]
fn a_dangling_link_is_refused_and_left_alone() {
    use placemat_core::board::write_target;
    let dir = tempfile::tempdir().unwrap();
    let link = dir.path().join("link.board");
    std::os::unix::fs::symlink(dir.path().join("gone.board"), &link).unwrap();
    assert!(matches!(save(&link, &board()), Err(SaveError::NotAFile)));
    assert!(write_target(&link).is_err());
    assert_eq!(names(dir.path()), ["link.board"]);
}

#[cfg(unix)]
#[test]
fn the_write_target_follows_a_link_and_moves_with_it() {
    use placemat_core::board::write_target;
    let dir = tempfile::tempdir().unwrap();
    let (one, two, link) = (
        dir.path().join("one.board"),
        dir.path().join("two.board"),
        dir.path().join("link.board"),
    );
    fs::write(&one, "placemat-board version=1\n").unwrap();
    fs::write(&two, "placemat-board version=1\n").unwrap();
    std::os::unix::fs::symlink(&one, &link).unwrap();
    assert_eq!(
        write_target(&link).unwrap(),
        fs::canonicalize(&one).unwrap()
    );
    fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(&two, &link).unwrap();
    assert_eq!(
        write_target(&link).unwrap(),
        fs::canonicalize(&two).unwrap()
    );
    let fresh = dir.path().join("fresh.board");
    assert_eq!(
        write_target(&fresh).unwrap(),
        fs::canonicalize(dir.path()).unwrap().join("fresh.board")
    );
}

#[cfg(unix)]
#[test]
fn a_stamped_read_matches_the_stamp_of_the_save_that_wrote_it() {
    use placemat_core::board::read_file_stamped;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    let saved = save(&path, &board()).unwrap();
    let (loaded, stamp) = read_file_stamped(&path).unwrap();
    assert_eq!(loaded.board, board());
    assert_eq!(stamp, saved.disk);
}

#[test]
fn an_empty_loaded_board_writes_and_loads_back() {
    let empty = placemat_core::board::Loaded::empty();
    assert!(empty.warnings.is_empty());
    assert_eq!(empty.access, placemat_core::board::Access::ReadWrite);
    let back = load(write(&empty.board).unwrap().as_bytes()).unwrap();
    assert_eq!(back.board.len(), 0);
}

#[cfg(windows)]
#[test]
fn save_refuses_read_only_target() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    fs::write(&path, "placemat-board version=1\n").unwrap();
    let mut permissions = fs::metadata(&path).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&path, permissions).unwrap();
    let r = save(&path, &board());
    assert!(
        matches!(r, Err(SaveError::Io(ref e)) if e.kind() == std::io::ErrorKind::PermissionDenied),
        "{r:?}"
    );
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "placemat-board version=1\n"
    );
    assert_eq!(names(dir.path()), ["x.board"]);
}

#[cfg(unix)]
#[test]
fn save_replaces_read_only_target_and_keeps_mode() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    fs::write(&path, "placemat-board version=1\n").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o444)).unwrap();
    save(&path, &board()).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), write(&board()).unwrap());
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o444
    );
}

#[cfg(unix)]
#[test]
fn a_link_loop_is_refused_and_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (dir.path().join("a.board"), dir.path().join("b.board"));
    std::os::unix::fs::symlink(&b, &a).unwrap();
    std::os::unix::fs::symlink(&a, &b).unwrap();
    let r = save(&a, &board());
    assert!(matches!(r, Err(SaveError::NotAFile)), "{r:?}");
    assert_eq!(names(dir.path()), ["a.board", "b.board"]);
}

#[test]
fn not_a_file_says_it_may_be_a_link_that_cannot_be_followed() {
    assert_eq!(
        SaveError::NotAFile.to_string(),
        "not a regular file, or a link that cannot be followed"
    );
}

#[test]
fn save_bytes_writes_new_bytes_and_leaves_no_temp() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.svg");
    let saved = save_bytes(&path, b"<svg/>").unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"<svg/>");
    assert_eq!(saved.bytes, 6);
    assert_eq!(names(dir.path()), ["x.svg"]);
}

#[test]
fn save_bytes_replaces_an_existing_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.png");
    fs::write(&path, b"old").unwrap();
    save_bytes(&path, b"new bytes").unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"new bytes");
    assert_eq!(names(dir.path()), ["x.png"]);
}

#[test]
fn save_bytes_refuses_a_directory() {
    let dir = tempfile::tempdir().unwrap();
    assert!(matches!(
        save_bytes(dir.path(), b"x"),
        Err(SaveError::NotAFile)
    ));
}

#[cfg(unix)]
#[test]
fn a_failed_byte_write_leaves_the_original() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.svg");
    fs::write(&path, b"old").unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o500)).unwrap();
    let r = save_bytes(&path, b"new");
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    assert!(
        matches!(r, Err(SaveError::Io(_))),
        "{r:?} (running as root defeats this test)"
    );
    assert_eq!(fs::read(&path).unwrap(), b"old");
    assert_eq!(names(dir.path()), ["x.svg"]);
}

#[test]
fn a_failed_save_speaks_of_the_file_not_a_board() {
    // The same writer saves exports, so its io message must fit any file.
    let e = SaveError::Io(std::io::Error::other("disk full"));
    assert_eq!(e.to_string(), "cannot save the file: disk full");
}

#[test]
fn an_exact_write_creates_and_replaces_like_any_save() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.svg");
    let saved = save_bytes_exact(&path, b"<svg/>", || true).unwrap();
    assert_eq!(
        (fs::read(&path).unwrap(), saved.bytes),
        (b"<svg/>".to_vec(), 6)
    );
    save_bytes_exact(&path, b"newer", || true).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"newer");
    assert_eq!(names(dir.path()), ["x.svg"]);
}

#[test]
fn an_exact_write_called_off_touches_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.svg");
    fs::write(&path, b"old").unwrap();
    // The question is asked with the temp file already filled, right before the rename.
    let mut seen = Vec::new();
    let r = save_bytes_exact(&path, b"new", || {
        seen = names(dir.path());
        false
    });
    assert!(matches!(r, Err(SaveError::Withdrawn)), "{r:?}");
    assert_eq!(seen.len(), 2, "{seen:?}");
    assert_eq!(fs::read(&path).unwrap(), b"old");
    assert_eq!(names(dir.path()), ["x.svg"]);
}

#[cfg(unix)]
#[test]
fn an_exact_write_refuses_a_link_and_leaves_what_it_points_at() {
    let dir = tempfile::tempdir().unwrap();
    let (board, link) = (dir.path().join("x.board"), dir.path().join("x.png"));
    fs::write(&board, b"board").unwrap();
    std::os::unix::fs::symlink(&board, &link).unwrap();
    let r = save_bytes_exact(&link, b"png", || true);
    assert!(matches!(r, Err(SaveError::NotAFile)), "{r:?}");
    assert_eq!(fs::read(&board).unwrap(), b"board");
    assert_eq!(names(dir.path()), ["x.board", "x.png"]);
}

// The last moment a link can appear: after the caller's final check, before the rename.
#[cfg(unix)]
#[test]
fn a_link_planted_at_the_last_moment_is_replaced_not_followed() {
    let dir = tempfile::tempdir().unwrap();
    let (board, out) = (dir.path().join("x.board"), dir.path().join("x.png"));
    fs::write(&board, b"board").unwrap();
    save_bytes_exact(&out, b"png", || {
        std::os::unix::fs::symlink(&board, &out).unwrap();
        true
    })
    .unwrap();
    assert_eq!(fs::read(&board).unwrap(), b"board");
    assert!(fs::symlink_metadata(&out).unwrap().is_file());
    assert_eq!(fs::read(&out).unwrap(), b"png");
}

// The folder is moved away with the temp file in it. On Windows, where the save holds no handle on
// the folder, where that file ends up is not promised.
#[test]
fn an_exact_write_called_off_after_its_folder_moved_leaves_the_target() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    fs::create_dir(d.join("sub")).unwrap();
    let target = d.join("sub").join("x.png");
    fs::write(&target, b"old").unwrap();
    let r = save_bytes_exact(&target, b"new", || {
        fs::rename(d.join("sub"), d.join("moved")).unwrap();
        fs::create_dir(d.join("sub")).unwrap();
        false
    });
    assert!(matches!(r, Err(SaveError::Withdrawn)), "{r:?}");
    assert_eq!(fs::read(d.join("moved").join("x.png")).unwrap(), b"old");
    assert!(!target.exists(), "the image reached the swapped-in folder");
}

/// What another program puts where the target's folder was, once it has moved it away.
#[cfg(unix)]
#[derive(Clone, Copy, Debug)]
enum Instead {
    Nothing,
    Folder,
    Link,
}

#[cfg(unix)]
#[test]
fn a_folder_swapped_during_an_exact_write_keeps_no_temp_file_and_loses_nothing() {
    for instead in [Instead::Nothing, Instead::Folder, Instead::Link] {
        for wanted in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let d = dir.path();
            let (sub, moved, other) = (d.join("sub"), d.join("moved"), d.join("other"));
            fs::create_dir(&sub).unwrap();
            fs::create_dir(&other).unwrap();
            fs::write(sub.join("x.png"), b"old").unwrap();
            fs::write(other.join("x.png"), b"other").unwrap();
            let r = save_bytes_exact(&sub.join("x.png"), b"new", || {
                fs::rename(&sub, &moved).unwrap();
                match instead {
                    Instead::Nothing => {}
                    Instead::Folder => fs::rename(&other, &sub).unwrap(),
                    Instead::Link => std::os::unix::fs::symlink(&other, &sub).unwrap(),
                }
                wanted
            });
            let case = format!("{instead:?}, wanted {wanted}");
            match r {
                Err(SaveError::Io(e)) if wanted => {
                    assert_eq!(e.kind(), std::io::ErrorKind::NotFound, "{case}");
                }
                Err(SaveError::Withdrawn) if !wanted => {}
                r => panic!("{case}: {r:?}"),
            }
            let there = if matches!(instead, Instead::Folder) {
                &sub
            } else {
                &other
            };
            assert_eq!(names(&moved), ["x.png"], "{case}: the moved folder");
            assert_eq!(names(there), ["x.png"], "{case}: the other folder");
            assert_eq!(fs::read(moved.join("x.png")).unwrap(), b"old", "{case}");
            assert_eq!(fs::read(there.join("x.png")).unwrap(), b"other", "{case}");
        }
    }
}

#[cfg(unix)]
#[test]
fn an_exact_write_refuses_a_folder_that_is_a_link() {
    let dir = tempfile::tempdir().unwrap();
    let (real, link) = (dir.path().join("real"), dir.path().join("link"));
    fs::create_dir(&real).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let r = save_bytes_exact(&link.join("x.png"), b"png", || true);
    assert!(matches!(r, Err(SaveError::Io(_))), "{r:?}");
    assert!(names(&real).is_empty(), "nothing went through the link");
}

#[cfg(unix)]
#[test]
fn a_folder_that_cannot_be_listed_still_takes_a_save() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.board");
    fs::write(&path, "placemat-board version=1\n").unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o300)).unwrap();
    let r = save(&path, &board());
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    assert!(
        r.unwrap().unconfirmed.is_some(),
        "the folder cannot be opened to sync it (running as root defeats this test)"
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), write(&board()).unwrap());
    assert_eq!(names(dir.path()), ["x.board"]);
}

#[cfg(unix)]
#[test]
fn the_root_folder_is_not_a_file() {
    let r = save(std::path::Path::new("/"), &board());
    assert!(matches!(r, Err(SaveError::NotAFile)), "{r:?}");
}

#[cfg(unix)]
#[test]
fn a_linked_folder_takes_a_save_that_follows_links() {
    let dir = tempfile::tempdir().unwrap();
    let (real, link) = (dir.path().join("real"), dir.path().join("link"));
    fs::create_dir(&real).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    save_bytes(&link.join("x.png"), b"png").unwrap();
    assert_eq!(fs::read(real.join("x.png")).unwrap(), b"png");
    assert_eq!(names(&real), ["x.png"]);
    assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
}
