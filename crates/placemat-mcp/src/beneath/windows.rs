//! Opening beneath a handle on the root, one component at a time, each open taking a reparse
//! point as itself and refusing it. The path was resolved before, so one met here was swapped
//! in since, or is a filter's file Placemat cannot tell from a link.

use std::fs::{DirEntry, File, Metadata, OpenOptions, ReadDir};
use std::io;
use std::os::windows::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};

use placemat_core::board::OpenError;
use windows_sys::Win32::Foundation::{
    NTSTATUS, STATUS_DELETE_PENDING, STATUS_FILE_IS_A_DIRECTORY, STATUS_IO_REPARSE_TAG_NOT_HANDLED,
    STATUS_NOT_A_DIRECTORY, STATUS_OBJECT_NAME_INVALID, STATUS_OBJECT_NAME_NOT_FOUND,
    STATUS_OBJECT_PATH_NOT_FOUND, STATUS_REPARSE_POINT_NOT_RESOLVED,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
};

use super::Kept;
use crate::confine::{component_ok, is_board_name};
use crate::error::ToolError;

mod nt;

#[cfg(test)]
pub(crate) use nt::fixture;
use nt::{Access, Kind, NtError, open_at};

/// The folder being served, and which folder that was when the server was built.
#[derive(Clone, Debug)]
pub(crate) struct Root {
    path: PathBuf,
    /// Volume serial number and file index; `None` when there was no folder to look at.
    identity: Option<(u64, u64)>,
}

impl Root {
    /// The root at `path`, which is canonical; the folder there now is the one served.
    pub(crate) fn new(path: PathBuf) -> Self {
        let identity = open_by_path(&path).ok().and_then(|f| identity(&f));
        Root { path, identity }
    }

    /// Opens the root for one call; `RootUnavailable` when it cannot be opened as a folder,
    /// is a reparse point, or is no longer the folder the server was built on.
    pub(crate) fn open(&self) -> Result<OpenRoot<'_>, ToolError> {
        let handle = open_by_path(&self.path).map_err(|_| ToolError::RootUnavailable)?;
        let plain = check(&handle, Kind::Folder).is_ok();
        match self.identity {
            Some(id) if plain && identity(&handle) == Some(id) => Ok(OpenRoot {
                path: &self.path,
                handle,
            }),
            _ => Err(ToolError::RootUnavailable),
        }
    }
}

/// The root opened by path as itself, a link included, so a link there is seen and refused.
fn open_by_path(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}

fn identity(handle: &File) -> Option<(u64, u64)> {
    let info = winapi_util::file::information(handle).ok()?;
    Some((info.volume_serial_number(), info.file_index()))
}

/// The root as one call sees it: the handle everything else is opened beneath.
pub(crate) struct OpenRoot<'a> {
    path: &'a Path,
    handle: File,
}

impl OpenRoot<'_> {
    /// The root's canonical path, for resolving a path under it.
    pub(crate) fn path(&self) -> &Path {
        self.path
    }

    /// Opens the file at `rel`, a resolved path from the root, for reading. `NotFound` when a
    /// component is gone, is now a reparse point or is of another type.
    pub(crate) fn file(&self, rel: &str) -> Result<File, ToolError> {
        let (folder, name) = rel.rsplit_once('/').unwrap_or(("", rel));
        let opened = self.descend(folder, Access::WALK).and_then(|parent| {
            let file = open_at(&parent, name, Kind::File, Access::READ)?;
            check(&file, Kind::File)?;
            Ok(file)
        });
        match opened {
            Ok(file) => Ok(file),
            Err(Failed::Refused) => Err(ToolError::NotFound),
            Err(Failed::Io(error)) => Err(OpenError::Io(error).into()),
        }
    }

    /// Opens the folder at `rel`, a resolved path from the root; empty for the root itself.
    /// Its names come from listing its path; each kept entry is reopened beneath the handle.
    pub(crate) fn folder(&self, rel: &str) -> io::Result<Folder> {
        let handle = self.descend(rel, Access::LIST).map_err(Failed::into_io)?;
        let names = std::fs::read_dir(self.join(rel))?;
        Ok(Folder { handle, names })
    }

    /// A new handle on the folder at `rel`, each component opened beneath the last, the final
    /// one with `last`; the root's own is a copy of the root handle.
    fn descend(&self, rel: &str, last: Access) -> Result<File, Failed> {
        let parts: Vec<&str> = rel.split('/').filter(|part| !part.is_empty()).collect();
        let mut held: Option<File> = None;
        for (i, part) in parts.iter().enumerate() {
            let access = if i + 1 == parts.len() {
                last
            } else {
                Access::WALK
            };
            let at = held.as_ref().unwrap_or(&self.handle);
            let next = open_at(at, part, Kind::Folder, access)?;
            check(&next, Kind::Folder)?;
            held = Some(next);
        }
        match held {
            Some(folder) => Ok(folder),
            None => self.handle.try_clone().map_err(Failed::Io),
        }
    }

    fn join(&self, rel: &str) -> PathBuf {
        let parts = rel.split('/').filter(|part| !part.is_empty());
        parts.fold(self.path.to_path_buf(), |path, part| path.join(part))
    }
}

/// Why an open beneath the root failed: a refusal answers `not_found`, the rest is I/O.
#[derive(Debug)]
enum Failed {
    Refused,
    Io(io::Error),
}

impl Failed {
    /// For a listing, where every failure is an `io::Error` and a refusal reads as not found.
    fn into_io(self) -> io::Error {
        match self {
            Failed::Refused => io::ErrorKind::NotFound.into(),
            Failed::Io(error) => error,
        }
    }
}

impl From<NtError> for Failed {
    fn from(error: NtError) -> Self {
        if refused(error.status) {
            Failed::Refused
        } else {
            Failed::Io(error.io())
        }
    }
}

/// The statuses that mean the name is gone, of another type, unusable or a reparse point;
/// denial, a sharing conflict and the rest pass through as I/O errors.
fn refused(status: NTSTATUS) -> bool {
    matches!(
        status,
        STATUS_OBJECT_NAME_NOT_FOUND
            | STATUS_OBJECT_PATH_NOT_FOUND
            | STATUS_NOT_A_DIRECTORY
            | STATUS_FILE_IS_A_DIRECTORY
            | STATUS_REPARSE_POINT_NOT_RESOLVED
            | STATUS_IO_REPARSE_TAG_NOT_HANDLED
            | STATUS_DELETE_PENDING
            | STATUS_OBJECT_NAME_INVALID
    )
}

/// The reparse rule and the type: a handle on a reparse point of any tag, or on another type
/// than `kind`, is refused. The metadata is the handle's own.
fn check(handle: &File, kind: Kind) -> Result<Metadata, Failed> {
    let meta = handle.metadata().map_err(Failed::Io)?;
    let shaped = match kind {
        Kind::Folder => meta.is_dir(),
        Kind::File => meta.is_file(),
    };
    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 || !shaped {
        return Err(Failed::Refused);
    }
    Ok(meta)
}

/// The entries of one folder, each with its name when it is worth keeping, else `None`.
pub(crate) struct Folder {
    handle: File,
    names: ReadDir,
}

impl Iterator for Folder {
    type Item = Option<(String, Kept)>;

    fn next(&mut self) -> Option<Self::Item> {
        let entry = self.names.next()?;
        Some(entry.ok().and_then(|e| keep(&self.handle, &e)))
    }
}

/// Keeps a board or a folder whose name passes the form rules, as reopened beneath `folder`:
/// links, other types, reparse points and entries that cannot be reopened are dropped. Only
/// a listed folder or board name is reopened, and a board only for its attributes.
fn keep(folder: &File, entry: &DirEntry) -> Option<(String, Kept)> {
    let name = entry.file_name().into_string().ok()?;
    if !component_ok(&name) {
        return None;
    }
    let listed = entry.file_type().ok()?;
    let (kind, access) = if listed.is_dir() {
        (Kind::Folder, Access::WALK)
    } else if listed.is_file() && is_board_name(&name) {
        (Kind::File, Access::STAT)
    } else {
        return None;
    };
    let handle = open_at(folder, &name, kind, access).ok()?;
    let meta = check(&handle, kind).ok()?;
    let kept = match kind {
        Kind::Folder => Kept::Folder,
        Kind::File => Kept::Board(meta.len()),
    };
    Some((name, kept))
}

#[cfg(test)]
mod tests;
