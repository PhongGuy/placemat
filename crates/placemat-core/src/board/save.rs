//! Saving a board over the file it was opened from, atomically: the new text goes to a temp file
//! beside the target and is renamed into place, so a crash or a full disk never leaves half a board.

use std::fs::{self, File, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};

use super::{Board, WriteError, write};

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
}

/// Writes `board`'s canonical text over the existing file at `path`, following symlinks, through
/// a temp file in the same directory that is synced and renamed into place. The original is never
/// truncated. On failure the temp file is removed and the original is untouched, except when only
/// the final directory sync fails: the new text is then already in place but not confirmed durable.
pub fn save(path: &Path, board: &Board) -> Result<(), SaveError> {
    // Refuse a read-only or oversized board before any file work, and resolve links so the
    // rename replaces the real file rather than the link.
    let text = write(board)?;
    let target = fs::canonicalize(path)?;
    let permissions = fs::metadata(&target)?.permissions();
    let (dir, temp) = temp_path(&target)?;
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let placed = fill(file, text.as_bytes(), permissions).and_then(|()| fs::rename(&temp, &target));
    if let Err(e) = placed {
        let _ = fs::remove_file(&temp);
        return Err(e.into());
    }
    sync_dir(&dir)?;
    Ok(())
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

/// Writes the text, gives the temp the target's permissions and syncs it to disk.
fn fill(mut file: File, bytes: &[u8], permissions: fs::Permissions) -> std::io::Result<()> {
    file.write_all(bytes)?;
    file.set_permissions(permissions)?;
    file.sync_all()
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
