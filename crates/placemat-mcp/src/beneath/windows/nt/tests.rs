//! What `open_at` returns on the runner for each case the design measured.

use std::fs::{File, OpenOptions};
use std::io::Read as _;
use std::os::windows::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};

use windows_sys::Win32::Foundation::{
    STATUS_ACCESS_DENIED, STATUS_FILE_IS_A_DIRECTORY, STATUS_NOT_A_DIRECTORY,
    STATUS_OBJECT_NAME_INVALID, STATUS_OBJECT_NAME_NOT_FOUND,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
};

use super::fixture::junction;
use super::{Access, Kind, NtError, open_at};

/// A root holding `x.board` ("x") and the empty folder `folder`, and a folder outside it
/// holding `inside.board`.
struct Tree {
    _dirs: [tempfile::TempDir; 2],
    root: PathBuf,
    outside: PathBuf,
}

impl Tree {
    fn new() -> Tree {
        let dirs = [(); 2].map(|()| tempfile::tempdir().unwrap());
        let [root, outside] = [0, 1].map(|i| dirs[i].path().to_path_buf());
        std::fs::write(root.join("x.board"), "x").unwrap();
        std::fs::create_dir(root.join("folder")).unwrap();
        std::fs::write(outside.join("inside.board"), "outside").unwrap();
        Tree {
            _dirs: dirs,
            root,
            outside,
        }
    }

    /// The root opened by path as `Root::open` opens it.
    fn handle(&self) -> File {
        by_path(&self.root)
    }
}

fn by_path(path: &Path) -> File {
    OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .unwrap()
}

fn status(got: Result<File, NtError>) -> i32 {
    match got {
        Ok(_) => panic!("opened"),
        Err(e) => e.status,
    }
}

fn reparse(file: &File) -> bool {
    file.metadata().unwrap().file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

fn text(mut file: &File) -> String {
    let mut text = String::new();
    file.read_to_string(&mut text).unwrap();
    text
}

#[test]
fn a_file_and_a_folder_open_under_each_mask_they_are_used_with() {
    let tree = Tree::new();
    let root = tree.handle();
    let file = open_at(&root, "x.board", Kind::File, Access::READ).unwrap();
    assert_eq!(text(&file), "x");
    let stat = open_at(&root, "x.board", Kind::File, Access::STAT).unwrap();
    assert_eq!(stat.metadata().unwrap().len(), 1);
    for access in [Access::WALK, Access::LIST] {
        let folder = open_at(&root, "folder", Kind::Folder, access).unwrap();
        let meta = folder.metadata().unwrap();
        assert!(meta.is_dir() && !reparse(&folder), "{access:?}");
    }
}

#[test]
fn a_name_in_another_case_opens_the_entry() {
    let tree = Tree::new();
    let file = open_at(&tree.handle(), "X.BOARD", Kind::File, Access::READ).unwrap();
    assert_eq!(text(&file), "x");
}

#[test]
fn each_measured_refusal_returns_its_status() {
    let tree = Tree::new();
    junction(&tree.root.join("junction"), &tree.outside);
    let root = tree.handle();
    let rows = [
        ("missing.board", Kind::File, STATUS_OBJECT_NAME_NOT_FOUND),
        ("missing", Kind::Folder, STATUS_OBJECT_NAME_NOT_FOUND),
        ("x.board", Kind::Folder, STATUS_NOT_A_DIRECTORY),
        ("folder", Kind::File, STATUS_FILE_IS_A_DIRECTORY),
        ("junction", Kind::File, STATUS_FILE_IS_A_DIRECTORY),
        (".", Kind::Folder, STATUS_OBJECT_NAME_INVALID),
        ("..", Kind::Folder, STATUS_OBJECT_NAME_INVALID),
        (r"folder\..\x.board", Kind::File, STATUS_OBJECT_NAME_INVALID),
    ];
    for (name, kind, want) in rows {
        let access = match kind {
            Kind::Folder => Access::WALK,
            Kind::File => Access::READ,
        };
        let got = status(open_at(&root, name, kind, access));
        assert_eq!(
            got as u32, want as u32,
            "{name:?} as {kind:?}: 0x{:08X}",
            got as u32
        );
    }
}

#[test]
fn a_name_too_long_for_its_length_field_is_invalid_without_a_call() {
    let tree = Tree::new();
    let name = "a".repeat(32_768);
    let got = status(open_at(&tree.handle(), &name, Kind::File, Access::READ));
    assert_eq!(got, STATUS_OBJECT_NAME_INVALID);
}

#[test]
fn a_status_converts_to_its_os_error() {
    let missing = NtError {
        status: STATUS_OBJECT_NAME_NOT_FOUND,
    }
    .io();
    assert_eq!(missing.raw_os_error(), Some(2));
    assert_eq!(missing.kind(), std::io::ErrorKind::NotFound);
    let denied = NtError {
        status: STATUS_ACCESS_DENIED,
    }
    .io();
    assert_eq!(denied.raw_os_error(), Some(5));
}

#[test]
fn a_link_opens_as_itself_and_shows_the_reparse_attribute() {
    let tree = Tree::new();
    junction(&tree.root.join("junction"), &tree.outside);
    std::os::windows::fs::symlink_dir(&tree.outside, tree.root.join("dirlink")).unwrap();
    std::os::windows::fs::symlink_file(
        tree.outside.join("inside.board"),
        tree.root.join("filelink.board"),
    )
    .unwrap();
    let root = tree.handle();
    for name in ["junction", "dirlink"] {
        let link = open_at(&root, name, Kind::Folder, Access::WALK).unwrap();
        assert!(reparse(&link), "{name}");
        // Nothing resolves beneath a link's own handle.
        let beneath = open_at(&link, "inside.board", Kind::File, Access::READ);
        assert_eq!(
            status(beneath),
            windows_sys::Win32::Foundation::STATUS_REPARSE_POINT_NOT_RESOLVED,
            "{name}"
        );
    }
    let file = open_at(&root, "filelink.board", Kind::File, Access::READ).unwrap();
    assert!(reparse(&file));
    assert_eq!(text(&file), "", "the link's own data, not its target's");
}

#[test]
fn a_tag_that_is_no_link_shows_the_reparse_attribute() {
    let tree = Tree::new();
    super::fixture::tagged_file(&tree.root.join("sock.board"));
    let tagged = tree.root.join("tagged");
    std::fs::create_dir(&tagged).unwrap();
    super::fixture::tag_folder(&tagged);
    let root = tree.handle();
    let file = open_at(&root, "sock.board", Kind::File, Access::READ).unwrap();
    assert!(reparse(&file) && !file.metadata().unwrap().file_type().is_symlink());
    let folder = open_at(&root, "tagged", Kind::Folder, Access::WALK).unwrap();
    assert!(reparse(&folder) && !folder.metadata().unwrap().file_type().is_symlink());
}

#[test]
fn a_held_folder_renamed_away_keeps_its_own_entries() {
    let tree = Tree::new();
    let d = tree.root.join("d");
    std::fs::create_dir(&d).unwrap();
    std::fs::write(d.join("inside.board"), "inside-d").unwrap();
    let held = open_at(&tree.handle(), "d", Kind::Folder, Access::WALK).unwrap();
    std::fs::rename(&d, tree.root.join("d2")).unwrap();
    junction(&d, &tree.outside);
    let file = open_at(&held, "inside.board", Kind::File, Access::READ).unwrap();
    assert_eq!(text(&file), "inside-d");
}

#[test]
fn a_held_folder_removed_and_replaced_by_a_junction_is_delete_pending() {
    let tree = Tree::new();
    let e = tree.root.join("e");
    std::fs::create_dir(&e).unwrap();
    let held = open_at(&tree.handle(), "e", Kind::Folder, Access::WALK).unwrap();
    std::fs::remove_dir(&e).unwrap();
    junction(&e, &tree.outside);
    let got = status(open_at(&held, "inside.board", Kind::File, Access::READ));
    assert_eq!(got, windows_sys::Win32::Foundation::STATUS_DELETE_PENDING);
}

#[test]
fn a_board_held_share_none_opens_for_its_attributes_only() {
    let tree = Tree::new();
    let _holder = OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(tree.root.join("x.board"))
        .unwrap();
    let root = tree.handle();
    let read = open_at(&root, "x.board", Kind::File, Access::READ);
    assert_eq!(
        status(read),
        windows_sys::Win32::Foundation::STATUS_SHARING_VIOLATION
    );
    let stat = open_at(&root, "x.board", Kind::File, Access::STAT).unwrap();
    assert_eq!(stat.metadata().unwrap().len(), 1);
}

/// Runs icacls on `path`; the ACL rule must take.
fn icacls(path: &Path, args: &[&str]) {
    let out = std::process::Command::new("icacls")
        .arg(path)
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "icacls {args:?}: {out:?}");
}

#[test]
fn a_board_whose_acl_denies_its_data_is_denied_data_but_not_its_attributes() {
    let tree = Tree::new();
    let path = tree.root.join("x.board");
    let user = std::env::var("USERNAME").unwrap();
    // `(RD)` denies the data alone; `(R)` would deny the attributes too.
    icacls(&path, &["/deny", &format!("{user}:(RD)")]);
    let root = tree.handle();
    let read = open_at(&root, "x.board", Kind::File, Access::READ).map(|_| ());
    let stat = open_at(&root, "x.board", Kind::File, Access::STAT)
        .map(|f| f.metadata().map(|m| m.len()).ok());
    icacls(&path, &["/remove:d", &user]);
    assert_eq!(
        read,
        Err(NtError {
            status: windows_sys::Win32::Foundation::STATUS_ACCESS_DENIED
        })
    );
    assert_eq!(
        stat,
        Ok(Some(1)),
        "the listing's STAT open of a denied board"
    );
}
