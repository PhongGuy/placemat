//! The swaps the Windows backend must survive, through the surface every backend exports: the
//! path is confined first, then a folder on it or the board is traded for a link to outside,
//! then it is opened.
#![cfg(windows)]

use std::os::windows::fs::{symlink_dir, symlink_file};
use std::path::{Path, PathBuf};

use super::Root;
use super::fixture::junction;
use crate::confine::{confine_board, confine_folder};
use crate::error::ToolError;

/// A canonical root holding `sub/a.board`, and a folder outside it, by its plain path as link
/// targets take it, holding another `a.board`.
struct Swap {
    _dirs: [tempfile::TempDir; 2],
    path: PathBuf,
    outside: PathBuf,
}

impl Swap {
    fn new() -> Swap {
        let dirs = [(); 2].map(|()| tempfile::tempdir().unwrap());
        let path = std::fs::canonicalize(dirs[0].path()).unwrap();
        let outside = dirs[1].path().to_path_buf();
        std::fs::create_dir(path.join("sub")).unwrap();
        std::fs::write(path.join("sub/a.board"), "inside").unwrap();
        std::fs::write(outside.join("a.board"), "outside").unwrap();
        Swap {
            _dirs: dirs,
            path,
            outside,
        }
    }

    /// Moves what is at `name` out of the way, so a link can take its name.
    fn away(&self, name: &str) -> PathBuf {
        let at = self.path.join(name);
        std::fs::rename(&at, self.path.join("gone")).unwrap();
        at
    }
}

/// Confines `sub/a.board` and `sub`, swaps `sub` for what `link` makes, and checks that
/// neither open goes through it.
fn a_folder_swapped_after_the_check_is_not_followed(link: fn(&Path, &Path)) {
    let swap = Swap::new();
    let root = Root::new(swap.path.clone());
    let root = root.open().unwrap();
    let board = confine_board(root.path(), "sub/a.board").unwrap();
    let folder = confine_folder(root.path(), "sub").unwrap();
    assert!(root.file(&board).is_ok(), "before the swap");
    let at = swap.away("sub");
    link(&at, &swap.outside);
    let got = root.file(&board);
    assert!(matches!(got, Err(ToolError::NotFound)), "{got:?}");
    assert!(root.folder(&folder).is_err(), "listed through the link");
}

#[test]
fn a_folder_swapped_for_a_junction_after_the_check_is_not_followed() {
    a_folder_swapped_after_the_check_is_not_followed(junction);
}

#[test]
fn a_folder_swapped_for_a_directory_symlink_after_the_check_is_not_followed() {
    a_folder_swapped_after_the_check_is_not_followed(|link, target| {
        symlink_dir(target, link).unwrap();
    });
}

#[test]
fn a_board_swapped_for_a_file_symlink_after_the_check_is_not_followed() {
    let swap = Swap::new();
    let root = Root::new(swap.path.clone());
    let root = root.open().unwrap();
    let board = confine_board(root.path(), "sub/a.board").unwrap();
    let at = swap.away("sub/a.board");
    symlink_file(swap.outside.join("a.board"), at).unwrap();
    let got = root.file(&board);
    assert!(matches!(got, Err(ToolError::NotFound)), "{got:?}");
}
