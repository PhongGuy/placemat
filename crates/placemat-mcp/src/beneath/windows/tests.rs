//! The reparse rule and the status mapping, on handles: what `file`, `folder` and the listing
//! do with a reparse point that is no link, which confinement alone would also refuse.

use std::os::windows::fs::symlink_file;
use std::path::PathBuf;

use windows_sys::Win32::Foundation::{
    STATUS_ACCESS_DENIED, STATUS_DELETE_PENDING, STATUS_FILE_IS_A_DIRECTORY,
    STATUS_IO_REPARSE_TAG_NOT_HANDLED, STATUS_NOT_A_DIRECTORY, STATUS_OBJECT_NAME_INVALID,
    STATUS_OBJECT_NAME_NOT_FOUND, STATUS_OBJECT_PATH_NOT_FOUND, STATUS_REPARSE_POINT_NOT_RESOLVED,
    STATUS_SHARING_VIOLATION, STATUS_UNSUCCESSFUL,
};

use super::fixture::{junction, tag_folder, tagged_file};
use super::nt::{Access, Kind, NtError, open_at};
use super::{Failed, Kept, Root, refused};
use crate::error::ToolError;

/// A canonical root holding `a.board` ("abc") and the folder `sub`.
fn served() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = std::fs::canonicalize(dir.path()).unwrap();
    std::fs::write(path.join("a.board"), "abc").unwrap();
    std::fs::create_dir(path.join("sub")).unwrap();
    (dir, path)
}

/// What the listing of `rel` keeps, in name order.
fn kept(root: &Root, rel: &str) -> Vec<(String, Kept)> {
    let open = root.open().unwrap();
    let mut kept: Vec<_> = open.folder(rel).unwrap().flatten().collect();
    kept.sort_by(|a, b| a.0.cmp(&b.0));
    kept
}

#[test]
fn each_refusal_status_is_not_found_and_the_rest_pass_through() {
    for status in [
        STATUS_OBJECT_NAME_NOT_FOUND,
        STATUS_OBJECT_PATH_NOT_FOUND,
        STATUS_NOT_A_DIRECTORY,
        STATUS_FILE_IS_A_DIRECTORY,
        STATUS_REPARSE_POINT_NOT_RESOLVED,
        STATUS_IO_REPARSE_TAG_NOT_HANDLED,
        STATUS_DELETE_PENDING,
        STATUS_OBJECT_NAME_INVALID,
    ] {
        assert!(refused(status), "0x{:08X}", status.cast_unsigned());
    }
    for status in [
        STATUS_ACCESS_DENIED,
        STATUS_SHARING_VIOLATION,
        STATUS_UNSUCCESSFUL,
    ] {
        assert!(!refused(status), "0x{:08X}", status.cast_unsigned());
    }
}

#[test]
fn the_listing_keeps_boards_with_their_length_and_folders_and_drops_links() {
    let (dir, path) = served();
    std::fs::write(path.join("notes.txt"), "x").unwrap();
    symlink_file(dir.path().join("a.board"), path.join("link.board")).unwrap();
    junction(&path.join("linkdir"), &path.join("sub"));
    std::fs::write(path.join("sub/in.board"), "inside").unwrap();
    let root = Root::new(path);
    let want = [
        ("a.board".to_owned(), Kept::Board(3)),
        ("sub".to_owned(), Kept::Folder),
    ];
    assert_eq!(kept(&root, ""), want);
    assert_eq!(
        kept(&root, "sub"),
        [("in.board".to_owned(), Kept::Board(6))]
    );
}

#[test]
fn a_board_carrying_a_tag_that_is_no_link_is_not_found_and_not_listed() {
    let (_dir, path) = served();
    tagged_file(&path.join("sock.board"));
    let root = Root::new(path);
    let got = root.open().unwrap().file("sock.board");
    assert!(matches!(got, Err(ToolError::NotFound)), "{got:?}");
    assert_eq!(
        kept(&root, ""),
        [
            ("a.board".to_owned(), Kept::Board(3)),
            ("sub".to_owned(), Kept::Folder),
        ]
    );
}

#[test]
fn a_folder_carrying_a_tag_that_is_no_link_is_refused_and_not_listed() {
    let (_dir, path) = served();
    std::fs::create_dir(path.join("tagged")).unwrap();
    tag_folder(&path.join("tagged"));
    let root = Root::new(path);
    let open = root.open().unwrap();
    let got = open.folder("tagged").map(|_| ());
    let error = got.unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::NotFound, "{error}");
    let got = open.file("tagged/x.board");
    assert!(matches!(got, Err(ToolError::NotFound)), "{got:?}");
    assert_eq!(
        kept(&root, ""),
        [
            ("a.board".to_owned(), Kept::Board(3)),
            ("sub".to_owned(), Kept::Folder),
        ]
    );
}

#[test]
fn a_folder_tagged_in_place_while_held_yields_nothing_beneath_it() {
    let (_dir, path) = served();
    let root = Root::new(path.clone());
    let open = root.open().unwrap();
    let held = open.descend("sub", Access::WALK).unwrap();
    tag_folder(&path.join("sub"));
    // Measured: 0xC0000280 beneath a folder made a junction in place (probe 3), 0xC0000279
    // beneath a third-party tag (round 2 F); this fixture's in-place third-party tag may give either.
    let status = open_at(&held, "x.board", Kind::File, Access::READ)
        .map(|_| ())
        .unwrap_err()
        .status;
    let measured = [
        STATUS_REPARSE_POINT_NOT_RESOLVED,
        STATUS_IO_REPARSE_TAG_NOT_HANDLED,
    ];
    assert!(
        measured.contains(&status),
        "0x{:08X}",
        status.cast_unsigned()
    );
    assert!(matches!(Failed::from(NtError { status }), Failed::Refused));
}

#[test]
fn a_root_that_is_no_plain_folder_is_unavailable() {
    let (_dir, path) = served();
    junction(&path.join("link"), &path.join("sub"));
    for rel in ["missing", "a.board", "link"] {
        let root = Root::new(path.join(rel));
        assert!(
            matches!(root.open(), Err(ToolError::RootUnavailable)),
            "{rel}"
        );
    }
}
