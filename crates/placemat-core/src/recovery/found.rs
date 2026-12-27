//! Finding what an earlier run left: the entries of the recovery folder that no process owns.

use std::cmp::Reverse;
use std::collections::BTreeSet;
use std::fs;
use std::io::{self, ErrorKind, Read as _};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::entry::{Entry, nonce_of, usable};
use super::line::{LINE_MAX, Meta, split};
use crate::board::{
    Access, DiskStamp, LIMITS, LoadError, Loaded, OpenError, load, newer_than_build,
};

/// A recovery copy nobody else owns. It stays locked, so no other window is offered it, until
/// this is dropped.
#[derive(Debug)]
#[non_exhaustive]
pub struct Found {
    entry: Entry,
    file: PathBuf,
    /// What its last line says, if that can be read.
    meta: Option<Meta>,
    newer: bool,
}

/// A board given back from its copy.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Restored {
    /// The board, which this build may save.
    pub loaded: Loaded,
    /// The name to show for it. It comes from a file and is not to be trusted.
    pub name: Option<String>,
    /// The board's file and what it holds now, only while that is what it held when the copy was
    /// made, and never a file in the recovery folder. Without it the board is to be treated as one
    /// that has no file.
    pub file: Option<(PathBuf, DiskStamp)>,
}

impl Found {
    /// The name to show for its board. It comes from a file and is not to be trusted.
    pub fn name(&self) -> Option<&str> {
        self.meta.as_ref()?.name.as_deref()
    }

    /// The copy's path.
    pub fn file(&self) -> &Path {
        &self.file
    }

    /// When the copy was made; `None` when it does not say.
    pub fn time(&self) -> Option<SystemTime> {
        self.meta.as_ref()?.time
    }

    /// Whether a newer Placemat made the copy, or the board in it.
    pub fn is_newer(&self) -> bool {
        self.newer
    }

    /// Gives the board back. Changes no file, so the copy stays until it is discarded and this can
    /// be called again. Fails when the copy cannot be read or loaded, and with
    /// `LoadError::Newer` when a newer Placemat made it, even if its board could be shown.
    pub fn restore(&self) -> Result<Restored, OpenError> {
        let bytes = read(&self.file)?;
        let (board, meta) = split(&bytes);
        let newer = meta.as_ref().and_then(|m| m.newer);
        if let Some(found) = newer.or_else(|| newer_than_build(board)) {
            return Err(LoadError::Newer { found }.into());
        }
        let loaded = load(board)?;
        // The loader knows more spellings of the header than the check above.
        if let Access::ReadOnly { found } = loaded.access {
            return Err(LoadError::Newer { found }.into());
        }
        let (name, file) = meta.map_or((None, None), |m| (m.name, m.file));
        let file = file.and_then(|(path, hash)| {
            let stamp = self.original(&path, &hash)?;
            Some((path, stamp))
        });
        Ok(Restored { loaded, name, file })
    }

    /// The stamp of the original at `path` if it still holds the bytes of `hash`. One that cannot
    /// be read counts as changed, so that no save replaces it unasked.
    fn original(&self, path: &Path, hash: &str) -> Option<DiskStamp> {
        let stamp = DiskStamp::of(path).ok().flatten()?;
        // Past the cap nothing is hashed, so a change there would go unseen.
        let whole = usize::try_from(stamp.size()).is_ok_and(|size| size <= LIMITS.hard_bytes);
        // A board saved into the recovery folder could be deleted with an offer. The stamp's path
        // is resolved, so a link there is seen too.
        let folder = fs::canonicalize(self.file.parent()?).ok()?;
        let outside = stamp.target().parent() != Some(folder.as_path());
        (whole && outside && stamp.sha256() == hash).then_some(stamp)
    }

    /// Removes the copy for good. After an error the entry and its lock stay, for another try. An
    /// entry another window took, because its lock file was deleted, is left to that window.
    pub fn discard(&self) -> io::Result<()> {
        self.entry.remove()
    }
}

/// The copies in `folder` that no process owns, newest first, each now locked. A missing folder
/// holds none. Fails when the folder is not a real one, cannot be read or cannot lock files, one
/// lock file that cannot be opened included; no entry then stays locked.
pub fn scan(folder: &Path) -> io::Result<Vec<Found>> {
    if !usable(folder)? {
        return Ok(Vec::new());
    }
    let mut nonces = BTreeSet::new();
    for file in fs::read_dir(folder)? {
        let name = file?.file_name();
        nonces.extend(name.to_str().and_then(nonce_of).map(str::to_owned));
    }
    let mut all = Vec::new();
    for nonce in nonces {
        if let Some(entry) = Entry::claim(folder, &nonce)? {
            all.extend(found(entry)?);
        }
    }
    all.sort_by_key(|(time, _)| Reverse(*time));
    Ok(all.into_iter().map(|(_, found)| found).collect())
}

/// What the claimed `entry` offers and the time to sort it by. `None` without a copy.
fn found(entry: Entry) -> io::Result<Option<(SystemTime, Found)>> {
    let file = entry.copy();
    let modified = match fs::symlink_metadata(&file) {
        Ok(meta) => meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    // One that cannot be read is still offered: it may be all that is left of the work.
    let (meta, newer) = match read(&file) {
        Ok(bytes) => {
            let (board, meta) = split(&bytes);
            let newer = meta.as_ref().is_some_and(|m| m.newer.is_some())
                || newer_than_build(board).is_some();
            (meta, newer)
        }
        Err(e) => (None, matches!(e, OpenError::Load(LoadError::Newer { .. }))),
    };
    let time = meta.as_ref().and_then(|m| m.time).unwrap_or(modified);
    let found = Found {
        entry,
        file,
        meta,
        newer,
    };
    Ok(Some((time, found)))
}

/// Reads a copy: a board of at most the size one may have, and its last line. A longer one is
/// `LoadError::Newer` when its header says so, else `OpenError::TooLarge`.
fn read(path: &Path) -> Result<Vec<u8>, OpenError> {
    let (file, _) = crate::fsx::open_regular(path)?.ok_or(OpenError::NotAFile)?;
    let max = LIMITS.hard_bytes + LINE_MAX;
    let cap = u64::try_from(max).unwrap_or(u64::MAX).saturating_add(1);
    let mut bytes = Vec::new();
    file.take(cap).read_to_end(&mut bytes)?;
    if bytes.len() <= max {
        return Ok(bytes);
    }
    Err(match newer_than_build(&bytes) {
        Some(found) => LoadError::Newer { found }.into(),
        None => OpenError::TooLarge,
    })
}
