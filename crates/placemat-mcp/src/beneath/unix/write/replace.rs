//! Reading a board through its folder's handle and replacing it only while it still holds the
//! bytes that were read: a temporary file beside it, synced, then renamed over it.

use std::fs::File;
use std::io::Read as _;
use std::os::fd::OwnedFd;

use placemat_core::board::{self, OpenError};
use rustix::fs::{
    AtFlags, FileType, Mode, OFlags, fchmod, fstat, fsync, openat, renameat, unlinkat,
};
use rustix::io::Errno;

use super::{CREATE, Class, Parent, Step, write_all};
use crate::error::ToolError;

/// A board as it was read: its bytes, and the permission bits its replacement keeps.
#[derive(Debug)]
pub(crate) struct Original {
    pub(crate) bytes: Vec<u8>,
    pub(crate) mode: Mode,
}

/// How a replace ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// The board holds the new bytes; `unconfirmed` when the folder sync failed.
    Replaced { unconfirmed: bool },
    /// The board or its folder is no longer what was read, and was left alone.
    Changed,
    /// The stop fired after the temporary file was written; the board is untouched.
    Stopped,
    /// A step failed, by class; the board is untouched.
    Failed(Class),
}

/// How a board to be replaced is opened: for writing too, so one the server may not write to is
/// refused, though nothing is ever written through the handle. Never waiting, as for a read.
const BOARD: OFlags = OFlags::RDWR
    .union(OFlags::NONBLOCK)
    .union(OFlags::NOCTTY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

/// How many temporary names are tried before a replace gives up.
const TEMP_TRIES: usize = 4;

/// The permissions a temporary file starts with, so it is never more open than the board.
const TEMP_MODE: Mode = Mode::from_raw_mode(0o600);

/// Whether an open's errno means the name is gone or no longer a plain file.
fn is_gone(errno: Errno) -> bool {
    // A folder refuses an open for writing. The last two are a socket's answer to an open, on
    // Linux and on macOS.
    matches!(
        errno,
        Errno::NOENT | Errno::LOOP | Errno::NOTDIR | Errno::ISDIR | Errno::NXIO | Errno::OPNOTSUPP
    )
}

/// What a failed open or read of the board answers: the write side's codes, never a failed
/// load, since nothing was loaded.
fn unread(errno: Errno) -> ToolError {
    if is_gone(errno) {
        ToolError::NotFound
    } else {
        ToolError::WriteFailed {
            class: Class::of(errno).as_str(),
        }
    }
}

impl Parent {
    /// Reads the board `name` here, capped as every board read is, keeping its mode. A board the
    /// server may not write to is a denied write.
    pub(crate) fn read(&self, name: &str) -> Result<Original, ToolError> {
        let file = openat(&self.handle, name, BOARD, Mode::empty()).map_err(unread)?;
        let stat = fstat(&file).map_err(unread)?;
        let (bytes, _) = board::read_bytes(File::from(file)).map_err(|error| match error {
            OpenError::Io(io) => unread(Errno::from_io_error(&io).unwrap_or(Errno::IO)),
            other @ (OpenError::NotAFile | OpenError::TooLarge | OpenError::Load(_) | _) => {
                other.into()
            }
        })?;
        Ok(Original {
            bytes,
            // Only the permission bits: setuid and setgid must not pass to a file the server owns.
            mode: Mode::from_raw_mode(stat.st_mode & 0o777),
        })
    }

    /// Replaces the board `name` with `bytes` and `mode` only while it still holds `expected`.
    /// `stop` is asked once, after the temporary file is whole. `in_place` is asked whether this
    /// folder is still where the path leads, before the temporary file is made and again once it
    /// is synced; a no is `Changed`. Every end but `Replaced` removes the temporary file again.
    pub(crate) fn replace(
        &self,
        name: &str,
        expected: &[u8],
        mode: Mode,
        bytes: &[u8],
        stop: &dyn Fn() -> bool,
        in_place: &dyn Fn() -> bool,
    ) -> Outcome {
        if !in_place() {
            return Outcome::Changed;
        }
        let (temp, file) = match self.temp(name) {
            Ok(made) => made,
            Err(outcome) => return outcome,
        };
        let filled = self
            .steps
            .at(Step::TempWrite)
            .and_then(|()| write_all(&file, bytes))
            .and_then(|()| self.steps.at(Step::TempChmod))
            .and_then(|()| fchmod(&file, mode))
            .and_then(|()| self.steps.at(Step::TempSync))
            .and_then(|()| fsync(&file));
        drop(file);
        let outcome = match filled {
            Err(errno) => Outcome::Failed(Class::of(errno)),
            Ok(()) if stop() => Outcome::Stopped,
            Ok(()) => self.rename_over(name, &temp, expected, in_place),
        };
        if !matches!(outcome, Outcome::Replaced { .. }) {
            let _ = unlinkat(&self.handle, temp.as_str(), AtFlags::empty());
        }
        outcome
    }

    /// Makes a temporary file beside `name` under a random name, trying a few names at most.
    fn temp(&self, name: &str) -> Result<(String, OwnedFd), Outcome> {
        for _ in 0..TEMP_TRIES {
            let mut raw = [0u8; 4];
            getrandom::fill(&mut raw).map_err(|_| Outcome::Failed(Class::Io))?;
            let temp = format!(".{name}.{}.tmp", hex::encode(raw));
            let made = self
                .steps
                .at(Step::TempCreate)
                .and_then(|()| openat(&self.handle, temp.as_str(), CREATE, TEMP_MODE));
            match made {
                Ok(file) => return Ok((temp, file)),
                Err(Errno::EXIST) => {}
                // The folder went away under the handle.
                Err(Errno::NOENT | Errno::NOTDIR) => return Err(Outcome::Changed),
                Err(errno) => return Err(Outcome::Failed(Class::of(errno))),
            }
        }
        Err(Outcome::Failed(Class::Io))
    }

    /// Renames the whole temporary file over `name` once the folder is seen to be `in_place` and
    /// the board to still hold `expected`, then syncs the folder.
    fn rename_over(
        &self,
        name: &str,
        temp: &str,
        expected: &[u8],
        in_place: &dyn Fn() -> bool,
    ) -> Outcome {
        // Asked before the comparison: a walk after it would widen the gap in which another
        // program's save is lost unseen.
        if !in_place() {
            return Outcome::Changed;
        }
        match self.unchanged(name, expected) {
            Ok(true) => {}
            Ok(false) => return Outcome::Changed,
            Err(errno) => return Outcome::Failed(Class::of(errno)),
        }
        let renamed = self
            .steps
            .at(Step::Rename)
            .and_then(|()| renameat(&self.handle, temp, &self.handle, name));
        match renamed {
            Ok(()) => {}
            // A folder now at the name.
            Err(Errno::ISDIR | Errno::NOTEMPTY | Errno::NOTDIR) => return Outcome::Changed,
            Err(errno) => return Outcome::Failed(Class::of(errno)),
        }
        let synced = self
            .steps
            .at(Step::SyncFolder)
            .and_then(|()| fsync(&self.handle));
        Outcome::Replaced {
            unconfirmed: synced.is_err(),
        }
    }

    /// Whether `name` is still a regular file holding exactly `expected`. Reading one byte past
    /// it tells a longer file apart without reading all of it.
    fn unchanged(&self, name: &str, expected: &[u8]) -> rustix::io::Result<bool> {
        let opened = self
            .steps
            .at(Step::Reopen)
            .and_then(|()| openat(&self.handle, name, BOARD, Mode::empty()));
        let board = match opened {
            Ok(board) => board,
            Err(errno) if is_gone(errno) => return Ok(false),
            Err(errno) => return Err(errno),
        };
        if FileType::from_raw_mode(fstat(&board)?.st_mode) != FileType::RegularFile {
            return Ok(false);
        }
        let cap = u64::try_from(expected.len())
            .unwrap_or(u64::MAX)
            .saturating_add(1);
        let mut now = Vec::with_capacity(expected.len());
        File::from(board)
            .take(cap)
            .read_to_end(&mut now)
            .map_err(|error| Errno::from_io_error(&error).unwrap_or(Errno::IO))?;
        Ok(now == expected)
    }
}
