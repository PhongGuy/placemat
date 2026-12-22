//! Opening beneath a handle on the root, one component at a time, following no link. The path
//! was resolved before, so it holds no links, and one met here was swapped in since.

use std::fs::File;
use std::io;
use std::os::fd::{BorrowedFd, OwnedFd};
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};

use placemat_core::board::OpenError;
use rustix::fs::{AtFlags, CWD, Dir, DirEntry, FileType, Mode, OFlags, openat, statat};
use rustix::io::Errno;

use super::Kept;
use crate::confine::{component_ok, is_board_name};
use crate::error::ToolError;

#[cfg_attr(not(test), expect(dead_code, reason = "create_board, wired in Task 6"))]
mod write;

pub use write::Step;
pub(crate) use write::{Missing, Refused, Removal, Steps};

/// How the root and every folder under it is opened.
const FOLDER: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

/// How a board is opened: never waiting, so a FIFO in its place cannot hang the call.
const FILE: OFlags = OFlags::RDONLY
    .union(OFlags::NONBLOCK)
    .union(OFlags::NOCTTY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

/// The folder being served, and which folder that was when the server was built.
#[derive(Clone, Debug)]
pub(crate) struct Root {
    path: PathBuf,
    /// Device and inode; `None` when there was no folder to look at.
    identity: Option<(u64, u64)>,
}

impl Root {
    /// The root at `path`, which is canonical; the folder there now is the one served.
    pub(crate) fn new(path: PathBuf) -> Self {
        let meta = std::fs::symlink_metadata(&path).ok();
        let identity = meta.map(|m| (m.dev(), m.ino()));
        Root { path, identity }
    }

    /// Opens the root for one call; `RootUnavailable` when it cannot be opened as a folder or
    /// is no longer the folder the server was built on.
    pub(crate) fn open(&self) -> Result<OpenRoot<'_>, ToolError> {
        let opened = openat(CWD, &self.path, FOLDER, Mode::empty())
            .map_err(|_| ToolError::RootUnavailable)?;
        let handle = File::from(opened);
        let meta = handle.metadata().map_err(|_| ToolError::RootUnavailable)?;
        if self.identity != Some((meta.dev(), meta.ino())) {
            return Err(ToolError::RootUnavailable);
        }
        Ok(OpenRoot {
            path: &self.path,
            handle: handle.into(),
        })
    }
}

/// The root as one call sees it: the handle everything else is opened beneath.
pub(crate) struct OpenRoot<'a> {
    path: &'a Path,
    handle: OwnedFd,
}

impl OpenRoot<'_> {
    /// The root's canonical path, for resolving a path under it.
    pub(crate) fn path(&self) -> &Path {
        self.path
    }

    /// Opens the file at `rel`, a resolved path from the root, without waiting; the caller
    /// checks on the handle that it is a regular file. `NotFound` when a component is gone, is
    /// now a link or is of another type.
    pub(crate) fn file(&self, rel: &str) -> Result<File, ToolError> {
        let (folder, name) = rel.rsplit_once('/').unwrap_or(("", rel));
        let opened = self
            .descend(folder)
            .and_then(|folder| openat(&folder, name, FILE, Mode::empty()));
        match opened {
            Ok(file) => Ok(file.into()),
            // The last two are a socket's answer to an open, on Linux and on macOS.
            Err(Errno::NOENT | Errno::LOOP | Errno::NOTDIR | Errno::NXIO | Errno::OPNOTSUPP) => {
                Err(ToolError::NotFound)
            }
            Err(error) => Err(OpenError::Io(error.into()).into()),
        }
    }

    /// Opens the folder at `rel`, a resolved path from the root; empty for the root itself.
    pub(crate) fn folder(&self, rel: &str) -> io::Result<Folder> {
        Ok(Folder(Dir::new(self.descend(rel)?)?))
    }

    /// A new handle on the folder at `rel`. It starts from `.`, not from a copy of the root's
    /// handle, since copies share one position in the listing.
    fn descend(&self, rel: &str) -> rustix::io::Result<OwnedFd> {
        let root = openat(&self.handle, ".", FOLDER, Mode::empty())?;
        rel.split('/')
            .filter(|part| !part.is_empty())
            .try_fold(root, |at, part| openat(&at, part, FOLDER, Mode::empty()))
    }
}

/// The entries of one folder, each with its name when it is worth keeping, else `None`. The
/// folder's own `.` and `..` are not entries.
pub(crate) struct Folder(Dir);

impl Iterator for Folder {
    type Item = Option<(String, Kept)>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let Ok(entry) = self.0.read()? else {
                return Some(None);
            };
            if !matches!(entry.file_name().to_bytes(), b"." | b"..") {
                return Some(self.0.fd().ok().and_then(|folder| keep(folder, &entry)));
            }
        }
    }
}

/// Keeps a board or a folder whose name passes the form rules; links, other file types and
/// entries whose name, type or length cannot be read are dropped.
fn keep(folder: BorrowedFd<'_>, entry: &DirEntry) -> Option<(String, Kept)> {
    let name = entry.file_name().to_str().ok()?;
    if !component_ok(name) {
        return None;
    }
    let kept = classify(folder, name, entry.file_type())?;
    Some((name.to_owned(), kept))
}

/// What the entry `name` of `folder` is kept as, given the type the listing named. Some file
/// systems name none, so `Unknown` is looked up, as is the length of a board.
fn classify(folder: BorrowedFd<'_>, name: &str, listed: FileType) -> Option<Kept> {
    if listed == FileType::Directory {
        return Some(Kept::Folder);
    }
    let maybe_board = listed == FileType::RegularFile && is_board_name(name);
    if !maybe_board && listed != FileType::Unknown {
        return None;
    }
    let stat = statat(folder, name, AtFlags::SYMLINK_NOFOLLOW).ok()?;
    let found = FileType::from_raw_mode(stat.st_mode);
    if found == FileType::Directory {
        return Some(Kept::Folder);
    }
    if found == FileType::RegularFile && is_board_name(name) {
        return u64::try_from(stat.st_size).ok().map(Kept::Board);
    }
    None
}

#[cfg(test)]
mod tests {
    use std::os::fd::AsFd as _;
    use std::os::unix::fs::symlink;

    use super::*;
    use crate::confine::{confine_board, confine_folder};

    /// A root holding `sub/a.board`, and a folder outside it holding another `a.board`.
    struct Swap {
        _dirs: [tempfile::TempDir; 2],
        path: PathBuf,
        outside: PathBuf,
    }

    impl Swap {
        fn new() -> Swap {
            let dirs = [(); 2].map(|()| tempfile::tempdir().unwrap());
            let [path, outside] = [0, 1].map(|i| std::fs::canonicalize(dirs[i].path()).unwrap());
            std::fs::create_dir(path.join("sub")).unwrap();
            std::fs::write(path.join("sub/a.board"), "inside").unwrap();
            std::fs::write(outside.join("a.board"), "outside").unwrap();
            Swap {
                _dirs: dirs,
                path,
                outside,
            }
        }

        /// Puts a link to `target` at `name`, moving what was there away.
        fn link(&self, name: &str, target: &Path) {
            std::fs::rename(self.path.join(name), self.path.join("gone")).unwrap();
            symlink(target, self.path.join(name)).unwrap();
        }
    }

    #[test]
    fn a_folder_swapped_for_a_link_after_the_check_is_not_followed() {
        let swap = Swap::new();
        let root = Root::new(swap.path.clone());
        let root = root.open().unwrap();
        let board = confine_board(root.path(), "sub/a.board").unwrap();
        let folder = confine_folder(root.path(), "sub").unwrap();
        assert!(root.file(&board).is_ok(), "before the swap");
        swap.link("sub", &swap.outside);
        let got = root.file(&board);
        assert!(matches!(got, Err(ToolError::NotFound)), "{got:?}");
        assert!(root.folder(&folder).is_err(), "listed through the link");
    }

    #[test]
    fn a_board_swapped_for_a_link_after_the_check_is_not_followed() {
        let swap = Swap::new();
        let root = Root::new(swap.path.clone());
        let root = root.open().unwrap();
        let board = confine_board(root.path(), "sub/a.board").unwrap();
        swap.link("sub/a.board", &swap.outside.join("a.board"));
        let got = root.file(&board);
        assert!(matches!(got, Err(ToolError::NotFound)), "{got:?}");
    }

    #[test]
    fn an_entry_listed_without_a_type_is_looked_up() {
        let swap = Swap::new();
        let sub = swap.path.join("sub");
        std::fs::write(sub.join("notes.txt"), "x").unwrap();
        std::fs::create_dir(sub.join("deeper")).unwrap();
        symlink(sub.join("a.board"), sub.join("link.board")).unwrap();
        symlink(sub.join("deeper"), sub.join("linkdir")).unwrap();
        let folder = File::open(&sub).unwrap();
        for (name, want) in [
            ("a.board", Some(Kept::Board(6))),
            ("deeper", Some(Kept::Folder)),
            ("notes.txt", None),
            ("link.board", None),
            ("linkdir", None),
            ("nope.board", None),
        ] {
            let got = classify(folder.as_fd(), name, FileType::Unknown);
            assert_eq!(got, want, "{name}");
        }
    }
}
