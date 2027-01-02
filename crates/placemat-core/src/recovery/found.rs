//! Finding what an earlier run left: the entries of the recovery folder that no process owns.

use std::cmp::Reverse;
use std::collections::BTreeSet;
use std::fs;
use std::io::{self, ErrorKind, Read as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

use super::entry::{Entry, Refused, Unread, nonce_of};
use super::line::{LINE_MAX, Meta, Place, split};
use crate::board::{
    Access, DiskStamp, LIMITS, LoadError, Loaded, OpenError, load, newer_header, newer_than_build,
};
use crate::state::usable;

/// A recovery copy nobody else owns. It stays locked, so no other window is offered it, until
/// this is dropped.
#[derive(Debug)]
#[non_exhaustive]
pub struct Found {
    entry: Entry,
    file: PathBuf,
    /// What its last line says, if that can be read.
    meta: Option<Meta>,
    /// The version of the first of its files that a newer Placemat made.
    newer: Option<u32>,
    /// `false` when `file` is a temp file whose write was cut short.
    whole: bool,
    /// Its other files that the scan could read, so that nothing in them is lost unseen. They may
    /// be gone.
    judged: Vec<PathBuf>,
    /// Whether `restore` gave its board back.
    given: AtomicBool,
}

#[cfg(test)]
thread_local! {
    /// How often this thread looked at an original.
    pub(super) static ORIGINALS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A board given back from its copy.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Restored {
    /// The board, which this build may save.
    pub loaded: Loaded,
    /// The name to show for it. It comes from a file and is not to be trusted.
    pub name: Option<String>,
    /// The board's file and what it holds now, only while its path leads to the file the user chose
    /// to write and that holds what it did when the copy was made, and never a file in the recovery
    /// folder. Without it the board is to be treated as one that has no file.
    pub file: Option<(PathBuf, DiskStamp)>,
}

impl Found {
    /// The name to show for its board. It comes from a file and is not to be trusted.
    pub fn name(&self) -> Option<&str> {
        self.meta.as_ref()?.name.as_deref()
    }

    /// The path of the copy, or of the temp file offered in its place.
    pub fn file(&self) -> &Path {
        &self.file
    }

    /// When the copy was made; `None` when it does not say.
    pub fn time(&self) -> Option<SystemTime> {
        self.meta.as_ref()?.time
    }

    /// Whether a newer Placemat made the copy, the board in it or a temp file beside it.
    pub fn is_newer(&self) -> bool {
        self.newer.is_some()
    }

    /// Gives the board back. Changes no file, so the copy stays until it is discarded and this can
    /// be called again. Fails when the copy cannot be read or loaded, with `LoadError::Newer` when
    /// [`is_newer`](Self::is_newer), even if its board could be shown, and with `OpenError::Io` of
    /// kind `UnexpectedEof` when its write was cut short, even if what is left loads.
    pub fn restore(&self) -> Result<Restored, OpenError> {
        let (loaded, meta) = self.load()?;
        let (name, file) = meta.map_or((None, None), |m| (m.name, m.file));
        let file = file.and_then(|place| {
            let stamp = self.original(&place)?;
            Some((place.path, stamp))
        });
        self.given.store(true, Ordering::Relaxed);
        Ok(Restored { loaded, name, file })
    }

    /// Whether [`restore`](Self::restore) would give the board back, with its errors. Reads the
    /// copy alone, and does not count as giving the board back.
    pub fn check(&self) -> Result<(), OpenError> {
        self.load().map(drop)
    }

    /// The board and what its last line says, by reading the copy alone; fails as
    /// [`restore`](Self::restore) does.
    pub(super) fn load(&self) -> Result<(Loaded, Option<Meta>), OpenError> {
        let bytes = read(&self.file)?;
        let (board, meta) = split(&bytes);
        if let Some(found) = self.newer.or_else(|| newer(board, meta.as_ref())) {
            return Err(LoadError::Newer { found }.into());
        }
        if !self.whole {
            let cut = "the write of this copy was cut short";
            return Err(io::Error::new(ErrorKind::UnexpectedEof, cut).into());
        }
        let loaded = load(board)?;
        // Whatever the check above saw, only what the loader lets this build save is given back.
        if let Access::ReadOnly { found } = loaded.access {
            return Err(LoadError::Newer { found }.into());
        }
        Ok((loaded, meta))
    }

    /// The stamp of the original at `place` if its path still leads to the chosen file and that
    /// holds the same bytes. One that cannot be read counts as changed, so that no save replaces it
    /// unasked.
    fn original(&self, place: &Place) -> Option<DiskStamp> {
        #[cfg(test)]
        ORIGINALS.set(ORIGINALS.get() + 1);
        let stamp = DiskStamp::of(&place.path).ok().flatten()?;
        // Past the cap nothing is hashed, so a change there would go unseen.
        let whole = usize::try_from(stamp.size()).is_ok_and(|size| size <= LIMITS.hard_bytes);
        // A board saved into the recovery folder could be deleted with an offer. The stamp's path
        // is resolved, so a link there is seen too.
        let folder = fs::canonicalize(self.file.parent()?).ok()?;
        let outside = stamp.target().parent() != Some(folder.as_path());
        // Equal bytes do not make another file the one the user chose: a link may have moved.
        let chosen = stamp.target() == place.target;
        (whole && outside && chosen && stamp.sha256() == place.base).then_some(stamp)
    }

    /// Removes for good the file offered and the entry's others that the scan could read. One it
    /// could not read stays, for the next scan to offer once this is dropped. After an error the
    /// entry and its lock stay, for another try. An entry another window took, because its lock
    /// file was deleted, is left to that window.
    pub fn discard(&self) -> io::Result<()> {
        self.entry.remove_only(&self.files())
    }

    /// Whether the offered file is the entry's copy and a regular file, not a link to one, with
    /// no temp file beside it. `false` when that cannot be told.
    pub(super) fn is_only_a_copy(&self) -> bool {
        self.file == self.entry.copy()
            && fs::symlink_metadata(&self.file).is_ok_and(|meta| meta.is_file())
            && self.entry.temps().is_ok_and(|temps| temps.is_empty())
    }

    /// Whether [`restore`](Self::restore) has given its board back.
    pub(super) fn was_given_back(&self) -> bool {
        self.given.load(Ordering::Relaxed)
    }

    /// The files that may go once the board is saved or given up: those the scan could read, and
    /// last the one offered. Any other may hold work nobody saw.
    fn files(&self) -> Vec<PathBuf> {
        let mut files = self.judged.clone();
        files.push(self.file.clone());
        files
    }

    /// The entry, still locked, and the only files of it that may go.
    pub(super) fn into_parts(self) -> (Entry, Vec<PathBuf>) {
        let files = self.files();
        (self.entry, files)
    }
}

/// What a scan found in the recovery folder.
#[derive(Debug, Default)]
#[non_exhaustive]
pub struct Scan {
    /// The copies no process owns, newest first, each locked until it is dropped.
    pub offers: Vec<Found>,
    /// The entries that had to be left alone, with their work as it was.
    pub unread: Vec<Unread>,
}

/// Looks for the copies in `folder` that no process owns, and locks them. What a write that was
/// cut short left is settled first, which never removes the only trace of a board. An entry whose
/// lock file cannot be made, opened or compared, or whose files cannot be looked at, is left alone
/// and reported beside the others. A missing folder holds none. Fails only when the folder is not a
/// real one, cannot be listed or cannot lock files; no entry then stays locked.
pub fn scan(folder: &Path) -> io::Result<Scan> {
    let mut scan = Scan::default();
    if !usable(folder, "recovery")? {
        return Ok(scan);
    }
    let mut nonces = BTreeSet::new();
    for file in fs::read_dir(folder)? {
        let name = file?.file_name();
        nonces.extend(name.to_str().and_then(nonce_of).map(str::to_owned));
    }
    let mut offers = Vec::new();
    for nonce in nonces {
        let claimed = Entry::claim(folder, &nonce);
        match claimed.and_then(|entry| entry.map_or(Ok(None), found)) {
            Ok(offer) => offers.extend(offer),
            Err(Refused::Entry(unread)) => scan.unread.push(unread),
            Err(Refused::Folder(e)) => return Err(e),
        }
    }
    offers.sort_by_key(|(time, _)| Reverse(*time));
    scan.offers = offers.into_iter().map(|(_, found)| found).collect();
    Ok(scan)
}

/// What is known of a file's board.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Proof {
    /// Nothing: the file could not be read, is not a regular one, or was not asked to load.
    Unknown,
    /// It does not load.
    Broken,
    /// It loads, and this build may save it.
    Loads,
}

/// One of an entry's files, as a scan sees it.
struct Seen {
    path: PathBuf,
    modified: SystemTime,
    meta: Option<Meta>,
    newer: Option<u32>,
    proof: Proof,
}

impl Seen {
    /// Looks at the file `path`, loading its board only if `prove`. `None` when nothing is there.
    fn look(path: PathBuf, prove: bool) -> io::Result<Option<Self>> {
        let stat = match fs::symlink_metadata(&path) {
            Ok(stat) => stat,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let mut seen = Self {
            path,
            modified: stat.modified()?,
            meta: None,
            newer: None,
            proof: Proof::Unknown,
        };
        match read(&seen.path) {
            Ok(bytes) => {
                let (board, meta) = split(&bytes);
                seen.newer = newer(board, meta.as_ref());
                seen.meta = meta;
                if prove && stat.is_file() {
                    seen.prove(board);
                }
            }
            Err(OpenError::Load(LoadError::Newer { found })) => seen.newer = Some(found),
            // Still offered or kept: it may be all that is left of the work.
            Err(_) => {}
        }
        Ok(Some(seen))
    }

    /// Finds out whether `board`, the file's own, loads.
    fn prove(&mut self, board: &[u8]) {
        self.proof = match load(board).map(|loaded| loaded.access) {
            Ok(Access::ReadWrite) => Proof::Loads,
            // `newer` sees such a header first, but the loader has the last word.
            Ok(Access::ReadOnly { found }) => {
                self.newer = Some(found);
                Proof::Unknown
            }
            Err(_) => Proof::Broken,
        };
    }

    /// Whether the file is known to be all that was to be written.
    fn finished(&self) -> bool {
        self.proof == Proof::Loads && self.meta.is_some()
    }

    /// Orders an entry's files by age. The line's time decides between two writes within one tick
    /// of the file system's clock.
    fn age(&self) -> (SystemTime, Option<SystemTime>) {
        (self.modified, self.meta.as_ref().and_then(|m| m.time))
    }
}

/// The version of a newer Placemat that wrote the line `meta` or the header of `board`. A header
/// is enough: a newer board this build cannot load must not pass for a broken one.
fn newer(board: &[u8], meta: Option<&Meta>) -> Option<u32> {
    meta.and_then(|m| m.newer)
        .or_else(|| newer_than_build(board))
        .or_else(|| newer_header(board))
}

/// The copy of `entry` and its temp files, newest first. Changes nothing.
fn look(entry: &Entry) -> io::Result<(Option<Seen>, Vec<Seen>)> {
    let mut temps = Vec::new();
    for temp in entry.temps()? {
        temps.extend(Seen::look(temp, true)?);
    }
    temps.sort_by_key(|temp| Reverse(temp.age()));
    // Loading a full board takes a while, so an ordinary start does without.
    let copy = Seen::look(entry.copy(), !temps.is_empty())?;
    Ok((copy, temps))
}

/// What the claimed `entry` offers and the time to sort it by, once its temp files are settled.
/// `None` when its files are gone. Refused, with nothing settled, when one cannot be looked at.
fn found(entry: Entry) -> Result<Option<(SystemTime, Found)>, Refused> {
    let (copy, temps) = match look(&entry) {
        Ok(files) => files,
        Err(e) => return entry.skip_empty(e),
    };
    let newer = copy.iter().chain(&temps).find_map(|seen| seen.newer);
    let mut judged: Vec<PathBuf> = (copy.iter().chain(&temps))
        .filter(|seen| seen.proof != Proof::Unknown)
        .map(|seen| seen.path.clone())
        .collect();
    let offer = if newer.is_some() {
        // This build cannot judge such an entry, so all of it stays as it is.
        let temp = temps.into_iter().find(|temp| temp.newer.is_some());
        copy.or(temp).map(|seen| (seen, true))
    } else {
        settle(&entry, copy, temps)
    };
    Ok(offer.map(|(seen, whole)| {
        let time = seen.meta.as_ref().and_then(|m| m.time);
        judged.retain(|file| *file != seen.path);
        let found = Found {
            entry,
            file: seen.path,
            meta: seen.meta,
            newer,
            whole,
            judged,
            given: AtomicBool::new(false),
        };
        (time.unwrap_or(seen.modified), found)
    }))
}

/// Settles what writes that were cut short left in `entry`: its copy and its temp files, newest
/// first, none of them newer than this build. Returns the file to offer and whether it is whole.
/// A step that fails leaves its files to the next scan.
fn settle(entry: &Entry, copy: Option<Seen>, mut temps: Vec<Seen>) -> Option<(Seen, bool)> {
    let latest = temps.iter().position(|temp| {
        // On a tie the temp file was written last.
        temp.finished() && copy.as_ref().is_none_or(|copy| temp.age() >= copy.age())
    });
    let kept = match (latest, copy) {
        (Some(at), copy) => {
            let mut temp = temps.remove(at);
            // A copy that could not be read may be better than its age says, so it is not replaced.
            let known = copy.is_none_or(|copy| copy.proof != Proof::Unknown);
            if !known || entry.promote(&temp.path).is_err() {
                return Some((temp, true));
            }
            temp.path = entry.copy();
            temp
        }
        (None, Some(copy)) => copy,
        (None, None) => return temps.into_iter().next().map(|temp| (temp, false)),
    };
    // Beside a copy that does not load, a temp file may be the only trace of the work, and one
    // that could not be read is not known to be worthless.
    if kept.proof == Proof::Loads {
        for temp in temps.iter().filter(|temp| temp.proof != Proof::Unknown) {
            let _ = entry.remove_temp(&temp.path);
        }
    }
    Some((kept, true))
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
    Err(match newer(&bytes, None) {
        Some(found) => LoadError::Newer { found }.into(),
        None => OpenError::TooLarge,
    })
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt as _;
    use std::time::{Duration, Instant};

    use super::found;
    use crate::recovery::entry::{Entry, Refused};
    use crate::recovery::scan;

    const NONCE: &str = "0123456789abcdef";
    const BOARD: &str = "placemat-board version=1\n";

    // Its lock is taken by then, and must be let go of again with nothing settled.
    #[test]
    fn a_claimed_entry_whose_files_cannot_be_looked_at_is_unread_and_free_again() {
        let dir = tempfile::tempdir().unwrap();
        let copy = dir.path().join(format!("{NONCE}.board"));
        let temp = dir.path().join(format!(".{NONCE}.board.aB3xyz89.tmp"));
        fs::write(&copy, BOARD).unwrap();
        fs::write(&temp, "cut").unwrap();
        let entry = Entry::claim(dir.path(), NONCE).unwrap().unwrap();
        let mode = |mode| fs::set_permissions(dir.path(), fs::Permissions::from_mode(mode));
        // The folder can still be listed, but nothing in it can be looked at.
        mode(0o600).unwrap();
        let got = found(entry);
        mode(0o700).unwrap();
        let Err(Refused::Entry(unread)) = got else {
            panic!("{got:?} (running as root defeats this test)");
        };
        // Only the listing says what is there, and that names the temp file.
        assert_eq!(unread.file, temp);
        assert_eq!(fs::read_to_string(&temp).unwrap(), "cut");
        assert_eq!(fs::read_to_string(&copy).unwrap(), BOARD);
        // A child another test is just starting may hold the lock a moment longer.
        let deadline = Instant::now() + Duration::from_secs(20);
        while scan(dir.path()).unwrap().offers.is_empty() {
            assert!(Instant::now() < deadline, "still locked");
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}
