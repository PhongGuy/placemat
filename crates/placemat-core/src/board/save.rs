//! Saving a board to its file, atomically: the new text goes to a temp file beside the target
//! and is renamed into place, so a crash or a full disk never leaves half a board.

use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};

use super::{Board, DiskStamp, WriteError, write};

/// Why a board was not saved.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SaveError {
    /// The board cannot be written at all; no file was touched.
    #[error(transparent)]
    Write(#[from] WriteError),
    /// The file system refused a step. No temp file remains, and the original is untouched unless
    /// only the final directory sync failed. Saving again is safe.
    #[error("cannot save the board: {0}")]
    Io(#[from] std::io::Error),
    /// The path names a directory, a dangling symlink or anything else but a regular file or a
    /// new name; nothing was touched.
    #[error("not a regular file")]
    NotAFile,
}

/// What a successful save wrote.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Saved {
    /// The stamp of the file as written.
    pub disk: DiskStamp,
    /// How many bytes were written.
    pub bytes: usize,
}

/// The file a save to `path` writes: an existing path with its symlinks resolved, or a new name
/// in its resolved parent directory. A dangling symlink fails with [`ErrorKind::NotFound`].
pub fn write_target(path: &Path) -> std::io::Result<PathBuf> {
    // Anything that exists, a link included, resolves whole, so a dangling link fails here
    // rather than creating the file it points at.
    if fs::symlink_metadata(path).is_ok() {
        return fs::canonicalize(path);
    }
    let name = path
        .file_name()
        .ok_or_else(|| std::io::Error::new(ErrorKind::InvalidInput, "not a file path"))?;
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    Ok(fs::canonicalize(parent)?.join(name))
}

/// Writes `board`'s canonical text to `path`, creating the file if it is new and following
/// symlinks, through a temp file in the same directory that is synced and renamed into place. The
/// original is never truncated. On failure the temp file is removed and the original is untouched,
/// except when only the final directory sync fails: the new text is then already in place but not
/// confirmed durable. On Windows a target with the read-only attribute is refused
/// (`SaveError::Io`, kind `PermissionDenied`) and left untouched; on Unix a read-only file in a
/// writable directory is replaced and keeps its mode.
pub fn save(path: &Path, board: &Board) -> Result<Saved, SaveError> {
    // Refuse a read-only or oversized board before any file work, and resolve links so the
    // rename replaces the real file rather than the link.
    let text = write(board)?;
    let target = write_target(path).map_err(|e| {
        let dangling = fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink());
        if dangling {
            SaveError::NotAFile
        } else {
            e.into()
        }
    })?;
    // A new file keeps the permissions `create_new` gives it; an existing one passes on its own.
    let permissions = match fs::metadata(&target) {
        Ok(meta) if meta.is_file() => Some(meta.permissions()),
        Ok(_) => return Err(SaveError::NotAFile),
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    let (dir, temp) = temp_path(&target)?;
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    // The rename keeps the temp's inode and mtime, so its metadata already stamps the target.
    let placed = fill(file, text.as_bytes(), permissions)
        .and_then(|meta| fs::rename(&temp, &target).map(|()| meta));
    let meta = match placed {
        Ok(meta) => meta,
        Err(e) => {
            let _ = fs::remove_file(&temp);
            return Err(e.into());
        }
    };
    sync_dir(&dir)?;
    Ok(Saved {
        disk: DiskStamp::new(target, &meta, text.as_bytes()),
        bytes: text.len(),
    })
}

/// The target's directory and a fresh `.<name>.<8 base62>.tmp` beside it.
fn temp_path(target: &Path) -> std::io::Result<(PathBuf, PathBuf)> {
    let invalid = || std::io::Error::new(std::io::ErrorKind::InvalidInput, "not a file path");
    let dir = target.parent().ok_or_else(invalid)?.to_path_buf();
    let name = target.file_name().ok_or_else(invalid)?.to_string_lossy();
    let suffix: String = std::iter::repeat_with(fastrand::alphanumeric)
        .take(8)
        .collect();
    let temp = dir.join(format!(".{name}.{suffix}.tmp"));
    Ok((dir, temp))
}

/// Writes the text, gives the temp the target's permissions if it had any, syncs it to disk and
/// returns its metadata.
fn fill(
    mut file: File,
    bytes: &[u8],
    permissions: Option<fs::Permissions>,
) -> std::io::Result<Metadata> {
    file.write_all(bytes)?;
    if let Some(permissions) = permissions {
        file.set_permissions(permissions)?;
    }
    file.sync_all()?;
    file.metadata()
}

/// Syncs the directory so the rename itself survives a crash; Windows cannot open a directory
/// as a file and commits the rename with its metadata, so there it does nothing.
#[cfg(unix)]
fn sync_dir(dir: &Path) -> std::io::Result<()> {
    File::open(dir)?.sync_all()
}

#[cfg(not(unix))]
fn sync_dir(_dir: &Path) -> std::io::Result<()> {
    Ok(())
}
