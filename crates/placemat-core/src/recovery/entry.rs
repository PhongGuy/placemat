//! One entry of the recovery folder: a copy and the lock file whose lock says that a running
//! process still owns it.

use std::fs::{self, DirBuilder, File, OpenOptions, TryLockError};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

/// Makes the private folder `folder`, or checks that what is there is a real folder and closes it
/// to other users.
pub(super) fn prepare(folder: &Path) -> io::Result<()> {
    // Not followed: a link could send private copies to a folder someone else reads.
    match fs::symlink_metadata(folder) {
        Ok(meta) if meta.is_dir() => close(folder, &meta),
        Ok(_) => Err(io::Error::new(
            ErrorKind::NotADirectory,
            "the recovery folder's place is taken by a file or a link",
        )),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            let mut builder = DirBuilder::new();
            builder.recursive(true);
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
            builder.create(folder)
        }
        Err(e) => Err(e),
    }
}

/// Gives `folder` mode 0700 unless it has it.
#[cfg(unix)]
fn close(folder: &Path, meta: &fs::Metadata) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    if meta.permissions().mode() & 0o777 == 0o700 {
        return Ok(());
    }
    fs::set_permissions(folder, fs::Permissions::from_mode(0o700))
}

/// Elsewhere the folder inherits its permissions from the user's own data folder.
#[cfg(not(unix))]
fn close(_folder: &Path, _meta: &fs::Metadata) -> io::Result<()> {
    Ok(())
}

/// An entry this process owns: its names, and the lock it holds until dropped.
#[derive(Debug)]
pub(super) struct Entry {
    folder: PathBuf,
    nonce: String,
    lock: File,
}

/// Whose lock file is in an entry's place. One deleted by hand can be made again by another
/// window, which then owns the entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Hold {
    /// The one this process holds.
    Ours,
    /// None, so no other process can see the lock.
    Gone,
    /// Another one: the entry is no longer ours to write or remove.
    Other,
}

impl Entry {
    /// Makes and locks the lock file of a new entry in `folder`; the copy itself is not made. A
    /// failure can leave lock files that a scan held at that moment; a later scan clears them.
    pub(super) fn create(folder: &Path) -> io::Result<Self> {
        for _ in 0..4 {
            let mut options = OpenOptions::new();
            // Writable, since an exclusive lock on NFS needs it.
            options.read(true).write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            let nonce = format!("{:016x}", fastrand::u64(..));
            let lock = match options.open(folder.join(format!("{nonce}.lock"))) {
                Ok(lock) => lock,
                Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            };
            let entry = Self {
                folder: folder.to_path_buf(),
                nonce,
                lock,
            };
            match taken(entry.lock.try_lock()) {
                // A scan may have locked the file first, or removed it before the lock was ours.
                Ok(true) if entry.hold()? == Hold::Ours => return Ok(entry),
                Ok(_) => {}
                // No scan can clear such a file where nothing locks, and every try would add one.
                Err(e) => {
                    let _ = fs::remove_file(entry.lock_file());
                    return Err(e);
                }
            }
        }
        Err(io::Error::new(
            ErrorKind::AlreadyExists,
            "no free name for a recovery copy",
        ))
    }

    /// The copy's path.
    pub(super) fn copy(&self) -> PathBuf {
        self.folder.join(format!("{}.board", self.nonce))
    }

    /// The lock file's path.
    pub(super) fn lock_file(&self) -> PathBuf {
        self.folder.join(format!("{}.lock", self.nonce))
    }

    /// Whose lock file is in this entry's place now.
    pub(super) fn hold(&self) -> io::Result<Hold> {
        let there = match fs::symlink_metadata(self.lock_file()) {
            Ok(meta) => meta,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Hold::Gone),
            Err(e) => return Err(e),
        };
        let held = self.lock.metadata()?;
        // The open handle keeps the inode from being used again.
        #[cfg(unix)]
        let same = {
            use std::os::unix::fs::MetadataExt as _;
            (held.dev(), held.ino()) == (there.dev(), there.ino())
        };
        // Not the creation time: NTFS gives a name made again within seconds the old one.
        #[cfg(not(unix))]
        let same = held.modified()? == there.modified()?;
        Ok(if same { Hold::Ours } else { Hold::Other })
    }

    /// Removes the entry's temp files, its copy and its lock file, in that order, so that what is
    /// left after an error is still locked. What is already gone counts as removed, and an entry
    /// another window took is left to it.
    pub(super) fn remove(&self) -> io::Result<()> {
        if self.hold()? == Hold::Other {
            return Ok(());
        }
        let files = match fs::read_dir(&self.folder) {
            Ok(files) => files,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        // The names an atomic save gives its temp files.
        let temp = format!(".{}.board.", self.nonce);
        for file in files {
            let file = file?;
            let name = file.file_name();
            if name
                .to_str()
                .is_some_and(|n| n.starts_with(&temp) && n.ends_with(".tmp"))
            {
                remove_file(&file.path())?;
            }
        }
        remove_file(&self.copy())?;
        remove_file(&self.lock_file())
    }
}

/// Removes the file `path`; one that is not there is no error.
fn remove_file(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Whether a try took the lock: `false` when another process holds it, an error when the folder
/// cannot lock files at all.
fn taken(tried: Result<(), TryLockError>) -> io::Result<bool> {
    match tried {
        Ok(()) => Ok(true),
        Err(TryLockError::WouldBlock) => Ok(false),
        Err(TryLockError::Error(e)) => Err(io::Error::new(
            e.kind(),
            format!("the recovery folder cannot lock files: {e}"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use std::fs::TryLockError;
    use std::io::{Error, ErrorKind};

    use super::taken;

    // No file system here lacks locks, so the answer is made up.
    #[test]
    fn a_held_lock_is_no_error_and_a_folder_without_locks_is_one() {
        assert!(taken(Ok(())).unwrap(), "free");
        assert!(!taken(Err(TryLockError::WouldBlock)).unwrap(), "held");
        let unsupported = Error::from(ErrorKind::Unsupported);
        let e = taken(Err(TryLockError::Error(unsupported))).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Unsupported);
        assert!(e.to_string().contains("cannot lock files"), "{e}");
    }
}
