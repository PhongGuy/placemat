//! Where there is no `openat`: everything is opened by path, so a folder or file swapped for a
//! link between the check and the open is followed, and a replaced root is not noticed.

use std::fs::{DirEntry, File, ReadDir};
use std::io;
use std::path::{Path, PathBuf};

use placemat_core::board::OpenError;

use super::Kept;
use crate::confine::{component_ok, is_board_name};
use crate::error::ToolError;

/// The folder being served.
#[derive(Clone, Debug)]
pub(crate) struct Root {
    path: PathBuf,
}

impl Root {
    /// The root at `path`, which is canonical.
    pub(crate) fn new(path: PathBuf) -> Self {
        Root { path }
    }

    /// The root for one call; `RootUnavailable` when no folder is there.
    pub(crate) fn open(&self) -> Result<OpenRoot<'_>, ToolError> {
        if !self.path.is_dir() {
            return Err(ToolError::RootUnavailable);
        }
        Ok(OpenRoot { path: &self.path })
    }
}

/// The root as one call sees it.
pub(crate) struct OpenRoot<'a> {
    path: &'a Path,
}

impl OpenRoot<'_> {
    /// The root's canonical path, for resolving a path under it.
    pub(crate) fn path(&self) -> &Path {
        self.path
    }

    /// Opens the file at `rel`, a resolved path from the root; `NotFound` when it is no file.
    pub(crate) fn file(&self, rel: &str) -> Result<File, ToolError> {
        let path = self.join(rel);
        let meta = std::fs::metadata(&path).map_err(OpenError::Io)?;
        if !meta.is_file() {
            return Err(ToolError::NotFound);
        }
        Ok(File::open(path).map_err(OpenError::Io)?)
    }

    /// Opens the folder at `rel`, a resolved path from the root; empty for the root itself.
    pub(crate) fn folder(&self, rel: &str) -> io::Result<Folder> {
        std::fs::read_dir(self.join(rel)).map(Folder)
    }

    fn join(&self, rel: &str) -> PathBuf {
        let parts = rel.split('/').filter(|part| !part.is_empty());
        parts.fold(self.path.to_path_buf(), |path, part| path.join(part))
    }
}

/// The entries of one folder, each with its name when it is worth keeping, else `None`.
pub(crate) struct Folder(ReadDir);

impl Iterator for Folder {
    type Item = Option<(String, Kept)>;

    fn next(&mut self) -> Option<Self::Item> {
        let entry = self.0.next()?;
        Some(entry.ok().and_then(|e| keep(&e)))
    }
}

/// Keeps a board or a folder whose name passes the form rules; links, other file types and
/// entries whose name, type or length cannot be read are dropped.
fn keep(entry: &DirEntry) -> Option<(String, Kept)> {
    let name = entry.file_name().into_string().ok()?;
    if !component_ok(&name) {
        return None;
    }
    let kind = entry.file_type().ok()?;
    if kind.is_dir() {
        return Some((name, Kept::Folder));
    }
    if kind.is_file() && is_board_name(&name) {
        let bytes = entry.metadata().ok()?.len();
        return Some((name, Kept::Board(bytes)));
    }
    None
}
