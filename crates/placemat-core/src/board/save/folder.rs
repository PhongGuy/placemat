//! The folder a save writes in. On Unix every step goes through one handle on it, so a folder
//! moved or swapped during the save keeps no temp file; elsewhere, and where the folder may not
//! be opened, the steps go by path.

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io;
#[cfg(unix)]
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};

use super::SaveError;

/// The folder a save writes in, opened once for the whole save.
#[derive(Debug)]
pub(super) struct Folder {
    path: PathBuf,
    /// None when the folder may not be opened, so the steps go by path.
    #[cfg(unix)]
    handle: Option<OwnedFd>,
}

impl Folder {
    /// Opens the folder `path`, which must not itself be a link; a real folder that may not be
    /// opened is written by path. Outside Unix nothing is opened or checked.
    pub(super) fn open(path: &Path) -> io::Result<Self> {
        Ok(Self {
            path: path.to_path_buf(),
            #[cfg(unix)]
            handle: match handle::open(path) {
                Ok(handle) => Some(handle),
                // Some systems refuse the handle on a folder that still takes a save by path. The
                // refused open never got to rule out a link, so that is asked here.
                Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                    if !fs::symlink_metadata(path)?.is_dir() {
                        return Err(e);
                    }
                    None
                }
                Err(e) => return Err(e),
            },
        })
    }

    /// The permissions of the regular file `name`, `None` when nothing is there; anything else is
    /// [`SaveError::NotAFile`]. Links are not followed.
    pub(super) fn permissions(&self, name: &OsStr) -> Result<Option<fs::Permissions>, SaveError> {
        #[cfg(unix)]
        if let Some(handle) = &self.handle {
            return handle::permissions(handle, name);
        }
        paths::permissions(&self.path, name)
    }

    /// Creates the file `temp`, which must not exist. With `private` it starts readable by its
    /// owner alone; outside Unix that is ignored.
    pub(super) fn create(&self, temp: &str, private: bool) -> io::Result<File> {
        #[cfg(unix)]
        if let Some(handle) = &self.handle {
            return handle::create(handle, temp, private);
        }
        paths::create(&self.path, temp, private)
    }

    /// Renames `temp` over `name`, if the folder's path still leads to `temp`.
    pub(super) fn replace(&self, temp: &str, name: &OsStr) -> io::Result<()> {
        #[cfg(unix)]
        if let Some(handle) = &self.handle {
            return handle::replace(handle, &self.path, temp, name);
        }
        paths::replace(&self.path, temp, name)
    }

    /// Removes `temp`.
    pub(super) fn remove(&self, temp: &str) -> io::Result<()> {
        #[cfg(unix)]
        if let Some(handle) = &self.handle {
            return handle::remove(handle, temp);
        }
        paths::remove(&self.path, temp)
    }

    /// Syncs the folder so a rename in it survives a crash; does nothing outside Unix, as Windows
    /// cannot open a folder as a file and commits the rename with its metadata.
    pub(super) fn sync(&self) -> io::Result<()> {
        #[cfg(unix)]
        if let Some(handle) = &self.handle {
            return handle::sync(handle);
        }
        paths::sync(&self.path)
    }
}

/// The steps through a handle on the folder.
#[cfg(unix)]
mod handle {
    use std::ffi::OsStr;
    use std::fs::{self, File};
    use std::io;
    use std::os::fd::{AsFd, OwnedFd};
    use std::os::unix::fs::PermissionsExt as _;
    use std::path::Path;

    use rustix::fs::{AtFlags, CWD, FileType, Mode, OFlags, openat, renameat, statat, unlinkat};
    use rustix::io::{Errno, retry_on_intr};
    use rustix::path::Arg;

    use super::SaveError;
    #[cfg(test)]
    use crate::board::save::tests;

    // Never opened for reading: a folder that can be written and searched but not listed takes a
    // save too. rustix has no name for the flag other systems use for that.
    #[cfg(target_os = "linux")]
    const SEARCH: OFlags = OFlags::PATH;
    #[cfg(not(target_os = "linux"))]
    const SEARCH: OFlags = OFlags::from_bits_retain(libc::O_SEARCH.cast_unsigned());

    const FOLDER: OFlags = SEARCH
        .union(OFlags::DIRECTORY)
        .union(OFlags::NOFOLLOW)
        .union(OFlags::CLOEXEC);

    const CREATE: OFlags = OFlags::WRONLY
        .union(OFlags::CREATE)
        .union(OFlags::EXCL)
        .union(OFlags::NOFOLLOW)
        .union(OFlags::CLOEXEC);

    /// Opens `path` beneath `at`, again when a signal interrupts it, as the standard library does.
    fn open_at(
        at: impl AsFd,
        path: impl Arg + Copy,
        flags: OFlags,
        mode: Mode,
    ) -> io::Result<OwnedFd> {
        Ok(retry_on_intr(|| openat(&at, path, flags, mode))?)
    }

    pub(super) fn open(path: &Path) -> io::Result<OwnedFd> {
        #[cfg(test)]
        tests::fault(tests::Step::Open)?;
        open_at(CWD, path, FOLDER, Mode::empty())
    }

    // The mode is narrower on macOS than the standard library's, and the same on Linux.
    #[allow(clippy::useless_conversion)]
    pub(super) fn permissions(
        folder: &OwnedFd,
        name: &OsStr,
    ) -> Result<Option<fs::Permissions>, SaveError> {
        let stat = match statat(folder, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(stat) => stat,
            Err(Errno::NOENT) => return Ok(None),
            Err(e) => return Err(io::Error::from(e).into()),
        };
        if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
            return Err(SaveError::NotAFile);
        }
        let mode = Mode::from_raw_mode(stat.st_mode).bits().into();
        Ok(Some(fs::Permissions::from_mode(mode)))
    }

    pub(super) fn create(folder: &OwnedFd, temp: &str, private: bool) -> io::Result<File> {
        let mode = Mode::from_raw_mode(if private { 0o600 } else { 0o666 });
        open_at(folder, temp, CREATE, mode).map(File::from)
    }

    pub(super) fn replace(
        folder: &OwnedFd,
        path: &Path,
        temp: &str,
        name: &OsStr,
    ) -> io::Result<()> {
        // A path that no longer leads to the temp file means the folder was moved or swapped, and
        // the rename would land in a folder the caller did not name. Nothing may come between.
        fs::symlink_metadata(path.join(temp))?;
        Ok(renameat(folder, temp, folder, name)?)
    }

    pub(super) fn remove(folder: &OwnedFd, temp: &str) -> io::Result<()> {
        Ok(unlinkat(folder, temp, AtFlags::empty())?)
    }

    pub(super) fn sync(folder: &OwnedFd) -> io::Result<()> {
        // The folder's own handle cannot be synced, so it is opened again for reading.
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
        File::from(open_at(folder, ".", flags, Mode::empty())?).sync_all()
    }
}

/// The steps by path, for a save that holds no handle on the folder.
mod paths {
    use std::ffi::OsStr;
    use std::fs::{self, File, OpenOptions};
    use std::io::{self, ErrorKind};
    use std::path::Path;

    use super::SaveError;

    pub(super) fn permissions(
        folder: &Path,
        name: &OsStr,
    ) -> Result<Option<fs::Permissions>, SaveError> {
        match fs::symlink_metadata(folder.join(name)) {
            Ok(meta) if meta.is_file() => Ok(Some(meta.permissions())),
            Ok(_) => Err(SaveError::NotAFile),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    #[cfg(unix)]
    pub(super) fn create(folder: &Path, temp: &str, private: bool) -> io::Result<File> {
        use std::os::unix::fs::OpenOptionsExt as _;
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(if private { 0o600 } else { 0o666 })
            .open(folder.join(temp))
    }

    #[cfg(not(unix))]
    pub(super) fn create(folder: &Path, temp: &str, _private: bool) -> io::Result<File> {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(folder.join(temp))
    }

    pub(super) fn replace(folder: &Path, temp: &str, name: &OsStr) -> io::Result<()> {
        fs::rename(folder.join(temp), folder.join(name))
    }

    pub(super) fn remove(folder: &Path, temp: &str) -> io::Result<()> {
        fs::remove_file(folder.join(temp))
    }

    #[cfg(unix)]
    pub(super) fn sync(folder: &Path) -> io::Result<()> {
        File::open(folder)?.sync_all()
    }

    #[cfg(not(unix))]
    pub(super) fn sync(_folder: &Path) -> io::Result<()> {
        Ok(())
    }
}
