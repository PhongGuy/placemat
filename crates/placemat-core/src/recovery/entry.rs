//! One entry of the recovery folder: a copy and the lock file whose lock says that a running
//! process still owns it.

use std::fs::{self, DirBuilder, File, OpenOptions, TryLockError};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use crate::update::{aged, is_nonce};

/// Makes the private folder `folder`, or checks that what is there is a real folder and closes it
/// to other users.
pub(super) fn prepare(folder: &Path) -> io::Result<()> {
    if usable(folder)? {
        return close(folder);
    }
    let mut builder = DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(folder)
}

/// Whether `folder` is there: `false` when nothing is, an error when it is not a real folder.
pub(super) fn usable(folder: &Path) -> io::Result<bool> {
    // Not followed: a link could send private copies to a folder someone else reads.
    match fs::symlink_metadata(folder) {
        Ok(meta) if meta.is_dir() => Ok(true),
        Ok(_) => Err(io::Error::new(
            ErrorKind::NotADirectory,
            "the recovery folder's place is taken by a file or a link",
        )),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Gives `folder` mode 0700 unless it has it.
#[cfg(unix)]
fn close(folder: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    if fs::symlink_metadata(folder)?.permissions().mode() & 0o777 == 0o700 {
        return Ok(());
    }
    fs::set_permissions(folder, fs::Permissions::from_mode(0o700))
}

/// Elsewhere the folder inherits its permissions from the user's own data folder.
#[cfg(not(unix))]
fn close(_folder: &Path) -> io::Result<()> {
    Ok(())
}

/// The nonce of the entry the file `name` belongs to, `None` when it is no entry's file.
pub(super) fn nonce_of(name: &str) -> Option<&str> {
    let nonce = match name.strip_prefix('.') {
        // The name an atomic save gives its temp file.
        Some(temp) => temp.strip_suffix(".tmp")?.split_once(".board.")?.0,
        None => name
            .strip_suffix(".board")
            .or_else(|| name.strip_suffix(".lock"))?,
    };
    is_nonce(nonce).then_some(nonce)
}

#[cfg(test)]
thread_local! {
    /// How many more lock files this thread finds taken when it makes them and gone when it opens
    /// them.
    static VANISHING: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Whether a claim on this thread finds a folder that cannot lock files.
    static LOCKLESS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Makes the lock file `path`, which must not be there.
fn make_lock(path: &Path) -> io::Result<File> {
    #[cfg(test)]
    if let Some(left) = VANISHING.get().checked_sub(1) {
        VANISHING.set(left);
        return Err(ErrorKind::AlreadyExists.into());
    }
    let mut options = OpenOptions::new();
    // Writable, since an exclusive lock on NFS needs it.
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

/// Opens the lock file `path`, or makes it; the flag says that this call made it. `None` only when
/// its folder is gone. Anything else is an error, also a link or a folder in its place, a file that
/// is gone again in every round, and what Windows says of one that is being deleted: whether work
/// is at stake is for the caller to see.
fn open_lock(path: &Path) -> io::Result<Option<(File, bool)>> {
    // Made first and opened second, since a look beforehand could not say who made it. Other
    // processes may take it away in between.
    for _ in 0..4 {
        match make_lock(path) {
            Ok(lock) => return Ok(Some((lock, true))),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        }
        // Looked at before it is opened, since a link must not be followed.
        let opened = fs::symlink_metadata(path).and_then(|meta| {
            if !meta.is_file() {
                return Err(io::Error::new(
                    ErrorKind::AlreadyExists,
                    "a link or a folder is in its lock file's place",
                ));
            }
            OpenOptions::new().read(true).write(true).open(path)
        });
        match opened {
            Ok(lock) => return Ok(Some((lock, false))),
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("its lock file keeps disappearing"))
}

/// The temp files of the entry `nonce` in `folder`; none when the folder is gone.
fn temps_of(folder: &Path, nonce: &str) -> io::Result<Vec<PathBuf>> {
    let files = match fs::read_dir(folder) {
        Ok(files) => files,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut temps = Vec::new();
    for file in files {
        let file = file?;
        let name = file.file_name();
        if name
            .to_str()
            .is_some_and(|n| n.starts_with('.') && nonce_of(n) == Some(nonce))
        {
            temps.push(file.path());
        }
    }
    Ok(temps)
}

/// Where the entry `nonce` in `folder` has work: whatever is in its copy's place, else a temp file.
/// `None` when it has neither.
fn work(folder: &Path, nonce: &str) -> io::Result<Option<PathBuf>> {
    // Temp files first, as one may be renamed to be the copy between the two looks.
    let temp = temps_of(folder, nonce)?.into_iter().next();
    let copy = copy_of(folder, nonce);
    match fs::symlink_metadata(&copy) {
        Ok(_) => Ok(Some(copy)),
        // A temp file is work whether or not the copy can be looked at.
        Err(e) if temp.is_none() && e.kind() != ErrorKind::NotFound => Err(e),
        Err(_) => Ok(temp),
    }
}

/// The path of the copy of the entry `nonce` in `folder`.
fn copy_of(folder: &Path, nonce: &str) -> PathBuf {
    folder.join(format!("{nonce}.board"))
}

/// An entry a scan had to leave alone, because its lock file could not be made or opened or its
/// files could not be looked at. Another window may own it, and none of its work was changed.
#[derive(Debug)]
#[non_exhaustive]
pub struct Unread {
    /// The entry's copy, or a temp file only when it has no copy. Where the folder does not say
    /// what is there, the one that was seen, or else the copy's path.
    pub file: PathBuf,
    /// Why the entry was left alone.
    pub error: io::Error,
}

/// Why an entry could not be claimed.
#[derive(Debug)]
pub(super) enum Refused {
    /// The folder cannot lock files, so no entry of it can be claimed.
    Folder(io::Error),
    /// This entry has work, or that cannot be told; the others may be fine.
    Entry(Unread),
}

/// What it comes to when `e` kept a scan from the entry `nonce` of `folder`: `None` if the entry
/// has no work, else, or when that cannot be told, a refusal of that entry alone.
fn skip_empty<T>(folder: &Path, nonce: &str, e: io::Error) -> Result<Option<T>, Refused> {
    // An owner removes its lock file last, and Windows refuses access to it meanwhile. Nothing is
    // left to offer by then, while work must not be passed over without a word.
    let file = match work(folder, nonce) {
        Ok(None) => return Ok(None),
        Ok(Some(file)) => file,
        Err(_) => copy_of(folder, nonce),
    };
    Err(Refused::Entry(Unread { file, error: e }))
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
    /// failure, or scans at the same moment, can leave empty lock files; a later scan clears them.
    pub(super) fn create(folder: &Path) -> io::Result<Self> {
        for _ in 0..4 {
            let nonce = format!("{:016x}", fastrand::u64(..));
            let lock = match make_lock(&folder.join(format!("{nonce}.lock"))) {
                Ok(lock) => lock,
                Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            };
            let entry = Self {
                folder: folder.to_path_buf(),
                nonce,
                lock,
            };
            if let Some(entry) = entry.take()? {
                return Ok(entry);
            }
        }
        Err(io::Error::new(
            ErrorKind::AlreadyExists,
            "no free name for a recovery copy",
        ))
    }

    /// The rest of [`create`](Self::create), once the lock file is made; `None` if a scan got to it
    /// first.
    fn take(self) -> io::Result<Option<Self>> {
        match taken(self.lock.try_lock()) {
            // A scan may have removed the file before the lock was ours.
            Ok(true) => Ok((self.hold()? == Hold::Ours).then_some(self)),
            // The scan leaves so young a file, and nothing was ever written under its name.
            Ok(false) => {
                if self.hold().is_ok_and(|hold| hold == Hold::Ours) {
                    let _ = fs::remove_file(self.lock_file());
                }
                Ok(None)
            }
            // No scan can clear such a file where nothing locks, and every try would add one.
            Err(e) => {
                let _ = fs::remove_file(self.lock_file());
                Err(e)
            }
        }
    }

    /// Takes the entry `nonce` of `folder` if no process owns it and it holds a copy or a temp
    /// file. A lock file with neither is removed once it is a minute old, or if this call made it.
    /// One that cannot be made, opened or compared refuses this entry, and only beside a copy or a
    /// temp file or when that cannot be told; a folder that cannot lock files refuses them all.
    pub(super) fn claim(folder: &Path, nonce: &str) -> Result<Option<Self>, Refused> {
        let path = folder.join(format!("{nonce}.lock"));
        let opened = open_lock(&path).or_else(|e| skip_empty(folder, nonce, e))?;
        let Some((lock, made)) = opened else {
            return Ok(None);
        };
        let entry = Self {
            folder: folder.to_path_buf(),
            nonce: nonce.to_owned(),
            lock,
        };
        entry.own(made)
    }

    /// The rest of [`claim`](Self::claim), once the lock file is open; `made` by it or not.
    fn own(self, made: bool) -> Result<Option<Self>, Refused> {
        let tried = self.lock.try_lock();
        #[cfg(test)]
        let tried = if LOCKLESS.get() {
            Err(TryLockError::Error(ErrorKind::Unsupported.into()))
        } else {
            tried
        };
        match taken(tried) {
            Ok(true) => {}
            Ok(false) => return Ok(None),
            Err(e) => {
                if made {
                    let _ = fs::remove_file(self.lock_file());
                }
                return Err(Refused::Folder(e));
            }
        }
        // Before the lock was ours the file could be removed, and made again by a new owner.
        let hold = self.hold().map(Some).or_else(|e| self.skip_empty(e))?;
        if hold != Some(Hold::Ours) {
            return Ok(None);
        }
        // Only now is what the folder holds settled: the owner may have removed the entry since it
        // was listed.
        match work(&self.folder, &self.nonce) {
            Ok(Some(_)) => return Ok(Some(self)),
            Ok(None) => {}
            Err(e) => return self.skip_empty(e),
        }
        // A young lock file may be one whose maker is about to lock it. One made here is not: an
        // entry seen gone stays gone. One whose age cannot be read is left to a later scan.
        if made || self.lock.metadata().is_ok_and(|meta| aged(&meta)) {
            let _ = fs::remove_file(self.lock_file());
        }
        Ok(None)
    }

    /// What a look at the entry's files that failed with `e` comes to: `None` if it has no work,
    /// else, or when that cannot be told, a refusal of this entry.
    pub(super) fn skip_empty<T>(&self, e: io::Error) -> Result<Option<T>, Refused> {
        skip_empty(&self.folder, &self.nonce, e)
    }

    /// The entry's temp files; none when the folder is gone.
    pub(super) fn temps(&self) -> io::Result<Vec<PathBuf>> {
        temps_of(&self.folder, &self.nonce)
    }

    /// The copy's path.
    pub(super) fn copy(&self) -> PathBuf {
        copy_of(&self.folder, &self.nonce)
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

    /// Makes the entry's temp file `temp` its copy, replacing the one there. After an error both
    /// are as they were.
    pub(super) fn promote(&self, temp: &Path) -> io::Result<()> {
        // A killed write may not have reached the disk, and the copy it replaces has. Writable,
        // since Windows syncs no other handle.
        OpenOptions::new().write(true).open(temp)?.sync_all()?;
        self.still_ours()?;
        fs::rename(temp, self.copy())
    }

    /// Removes `temp`, one of the entry's temp files, and nothing else.
    pub(super) fn remove_temp(&self, temp: &Path) -> io::Result<()> {
        self.still_ours()?;
        remove_file(temp)
    }

    /// An error unless the lock file in place is the one this process holds.
    fn still_ours(&self) -> io::Result<()> {
        match self.hold()? {
            Hold::Ours => Ok(()),
            Hold::Gone | Hold::Other => Err(io::Error::other(
                "the copy's lock file was deleted or replaced",
            )),
        }
    }

    /// Removes the entry's temp files, its copy and its lock file, in that order, so that what is
    /// left after an error is still locked. What is already gone counts as removed, and an entry
    /// another window took is left to it.
    pub(super) fn remove(&self) -> io::Result<()> {
        if self.hold()? == Hold::Other {
            return Ok(());
        }
        for temp in self.temps()? {
            remove_file(&temp)?;
        }
        remove_file(&self.copy())?;
        remove_file(&self.lock_file())
    }

    /// Removes `files`, all of them the entry's own, in that order, and the lock file only if no
    /// copy or temp file is left. Otherwise as [`remove`](Self::remove).
    pub(super) fn remove_only(&self, files: &[PathBuf]) -> io::Result<()> {
        if self.hold()? == Hold::Other {
            return Ok(());
        }
        for file in files {
            remove_file(file)?;
        }
        if work(&self.folder, &self.nonce)?.is_some() {
            return Ok(());
        }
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
    use std::fs::{self, File, TryLockError};
    use std::io::{Error, ErrorKind};
    use std::path::{Path, PathBuf};
    use std::time::{Duration, SystemTime};

    use super::{Entry, LOCKLESS, Refused, Unread, VANISHING, nonce_of, open_lock, taken};
    use crate::recovery::scan;

    const NONCE: &str = "0123456789abcdef";

    /// The entry [`NONCE`] of `folder` with its lock file open and not yet locked.
    fn opened(folder: &Path) -> (Entry, bool) {
        let (lock, made) = open_lock(&folder.join(format!("{NONCE}.lock")))
            .unwrap()
            .unwrap();
        let entry = Entry {
            folder: folder.to_path_buf(),
            nonce: NONCE.to_owned(),
            lock,
        };
        (entry, made)
    }

    #[test]
    fn only_an_entrys_own_files_name_its_nonce() {
        for name in ["N.board", "N.lock", ".N.board.aB3xyz89.tmp"] {
            assert_eq!(nonce_of(&name.replace('N', NONCE)), Some(NONCE), "{name}");
        }
        for name in [
            "N",
            "N.tmp",
            ".N.board",
            ".N.lock",
            ".N.board.tmp",
            "N.board.aB3xyz89.tmp",
            "xN.board",
            "mine.board",
        ] {
            assert_eq!(nonce_of(&name.replace('N', NONCE)), None, "{name}");
        }
    }

    // Two scans at once: the entry was listed, then removed by the one that took it first.
    #[test]
    fn a_claim_of_an_entry_that_is_gone_leaves_no_lock_file() {
        let dir = tempfile::tempdir().unwrap();
        assert!(Entry::claim(dir.path(), NONCE).unwrap().is_none());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
        let gone = dir.path().join("gone");
        assert!(Entry::claim(&gone, NONCE).unwrap().is_none());
        assert!(!gone.exists(), "made the folder");
    }

    #[test]
    fn a_lock_file_removed_or_replaced_before_it_is_locked_is_not_ours() {
        let dir = tempfile::tempdir().unwrap();
        let lock = dir.path().join(format!("{NONCE}.lock"));
        let copy = lock.with_extension("board");
        for (replaced, copied) in [(false, true), (true, false), (true, true)] {
            fs::write(&lock, "").unwrap();
            if copied {
                fs::write(&copy, "work").unwrap();
            }
            let (entry, made) = opened(dir.path());
            assert!(!made, "it was there");
            // The wait gives the new lock file another time.
            std::thread::sleep(Duration::from_millis(50));
            fs::remove_file(&lock).unwrap();
            if replaced {
                // Old, so that only its owner keeps it from being removed.
                let hour = Duration::from_secs(3600);
                let theirs = File::create_new(&lock).unwrap();
                theirs.set_modified(SystemTime::now() - hour).unwrap();
            }
            let case = format!("replaced {replaced}, copied {copied}");
            // Made or not, nothing of the other owner's may go.
            assert!(entry.own(true).unwrap().is_none(), "{case}");
            assert_eq!((lock.exists(), copy.exists()), (replaced, copied), "{case}");
            for file in [&lock, &copy] {
                let _ = fs::remove_file(file);
            }
        }
    }

    // Its maker finds the lock taken, or gets it a moment later: the file must still be there.
    #[test]
    fn a_lock_file_just_made_by_its_owner_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let (owner, made) = opened(dir.path());
        assert!(made, "it was not there");
        assert!(Entry::claim(dir.path(), NONCE).unwrap().is_none());
        assert!(taken(owner.lock.try_lock()).unwrap(), "the claim kept it");
        assert_eq!(owner.hold().unwrap(), super::Hold::Ours);
    }

    // The scan leaves so young a file to its maker, which goes on to another name.
    #[test]
    fn a_lock_file_a_scan_locked_first_is_removed_by_its_maker_unless_replaced() {
        for replaced in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let (entry, made) = opened(dir.path());
            assert!(made, "it was not there");
            let lock = entry.lock_file();
            let scan = File::open(&lock).unwrap();
            assert!(taken(scan.try_lock()).unwrap(), "the scan is not first");
            if replaced {
                // The wait gives the new lock file another time.
                std::thread::sleep(Duration::from_millis(50));
                fs::remove_file(&lock).unwrap();
                fs::write(&lock, "").unwrap();
            }
            assert!(entry.take().unwrap().is_none(), "replaced {replaced}");
            assert_eq!(lock.exists(), replaced, "replaced {replaced}");
        }
    }

    // Another window may own the entry by now, so its files are no longer ours to settle.
    #[test]
    fn a_temp_file_is_neither_renamed_nor_removed_once_the_lock_file_is_lost() {
        for replaced in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let temp = dir.path().join(format!(".{NONCE}.board.aB3xyz89.tmp"));
            fs::write(&temp, "temp").unwrap();
            let entry = Entry::claim(dir.path(), NONCE).unwrap().unwrap();
            fs::write(entry.copy(), "copy").unwrap();
            // The wait gives the new lock file another time.
            std::thread::sleep(Duration::from_millis(50));
            fs::remove_file(entry.lock_file()).unwrap();
            if replaced {
                fs::write(entry.lock_file(), "").unwrap();
            }
            assert!(entry.promote(&temp).is_err(), "replaced {replaced}");
            assert!(entry.remove_temp(&temp).is_err(), "replaced {replaced}");
            assert_eq!(fs::read_to_string(&temp).unwrap(), "temp");
            assert_eq!(fs::read_to_string(entry.copy()).unwrap(), "copy");
        }
    }

    #[test]
    fn a_temp_file_alone_keeps_its_old_lock_file() {
        let dir = tempfile::tempdir().unwrap();
        let temp = dir.path().join(format!(".{NONCE}.board.aB3xyz89.tmp"));
        fs::write(&temp, "work").unwrap();
        let lock = File::create_new(dir.path().join(format!("{NONCE}.lock"))).unwrap();
        lock.set_modified(SystemTime::now() - Duration::from_secs(3600))
            .unwrap();
        let entry = Entry::claim(dir.path(), NONCE).unwrap().unwrap();
        assert!(entry.lock_file().is_file(), "the lock is gone");
        assert!(temp.is_file(), "the temp file is gone");
    }

    /// What the claim of [`NONCE`] in `folder`, which must leave the entry alone, says of it: its
    /// file, and the kind and text of the error.
    fn left_alone(folder: &Path) -> (PathBuf, ErrorKind, String) {
        match Entry::claim(folder, NONCE) {
            Err(Refused::Entry(Unread { file, error })) => (file, error.kind(), error.to_string()),
            other => panic!("{other:?}"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_or_folder_in_the_lock_files_place_is_not_followed_or_removed() {
        let dir = tempfile::tempdir().unwrap();
        let copy = dir.path().join(format!("{NONCE}.board"));
        fs::write(dir.path().join("mine"), "mine").unwrap();
        let lock = dir.path().join(format!("{NONCE}.lock"));
        std::os::unix::fs::symlink(dir.path().join("mine"), &lock).unwrap();
        assert!(Entry::claim(dir.path(), NONCE).unwrap().is_none(), "alone");
        fs::write(&copy, "work").unwrap();
        let why = "a link or a folder is in its lock file's place";
        let taken = (copy.clone(), ErrorKind::AlreadyExists, why.to_owned());
        assert_eq!(left_alone(dir.path()), taken, "link");
        assert!(lock.is_symlink(), "the link is gone");
        fs::remove_file(&lock).unwrap();
        fs::create_dir(&lock).unwrap();
        assert_eq!(left_alone(dir.path()), taken, "folder");
        assert!(lock.is_dir(), "the folder is gone");
        assert_eq!(fs::read_to_string(&copy).unwrap(), "work");
    }

    // Only other processes can do this, so it is made up.
    #[test]
    fn a_lock_file_that_vanishes_in_every_round_leaves_its_copy_alone() {
        let dir = tempfile::tempdir().unwrap();
        VANISHING.set(4);
        assert!(Entry::claim(dir.path(), NONCE).unwrap().is_none(), "alone");
        assert_eq!(VANISHING.get(), 0, "fewer rounds");
        let copy = dir.path().join(format!("{NONCE}.board"));
        fs::write(&copy, "work").unwrap();
        VANISHING.set(4);
        let why = "its lock file keeps disappearing".to_owned();
        assert_eq!(
            left_alone(dir.path()),
            (copy.clone(), ErrorKind::Other, why)
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        assert_eq!(fs::read_to_string(&copy).unwrap(), "work");
        VANISHING.set(3);
        let entry = Entry::claim(dir.path(), NONCE).unwrap();
        assert!(entry.is_some(), "the last round is not tried");
    }

    // Reported once for the folder, not as one unread entry after another.
    #[test]
    fn a_folder_that_cannot_lock_files_fails_the_scan_and_stays_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        for digit in ["0", "1"] {
            let copy = dir.path().join(format!("{}.board", digit.repeat(16)));
            fs::write(copy, "work").unwrap();
        }
        LOCKLESS.set(true);
        let failed = scan(dir.path());
        LOCKLESS.set(false);
        assert_eq!(failed.unwrap_err().kind(), ErrorKind::Unsupported);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
        assert_eq!(scan(dir.path()).unwrap().offers.len(), 2);
    }

    // Mode 0600 lets the folder be listed, while nothing in it can be looked at.
    #[cfg(unix)]
    #[test]
    fn a_lock_file_that_cannot_be_looked_at_once_locked_is_reported() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let copy = dir.path().join(format!("{NONCE}.board"));
        fs::write(&copy, "work").unwrap();
        let (entry, made) = opened(dir.path());
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o600)).unwrap();
        let owned = entry.own(made);
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        match owned {
            Err(Refused::Entry(unread)) => {
                assert_eq!(unread.file, copy);
                assert_eq!(unread.error.kind(), ErrorKind::PermissionDenied);
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(fs::read_to_string(&copy).unwrap(), "work");
    }

    // Mode 0300 lets the lock file be compared, while the folder's files cannot be listed.
    #[cfg(unix)]
    #[test]
    fn a_folder_that_cannot_be_listed_once_the_lock_is_ours_is_reported() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let copy = dir.path().join(format!("{NONCE}.board"));
        fs::write(&copy, "work").unwrap();
        let (entry, made) = opened(dir.path());
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o300)).unwrap();
        let held = entry.hold();
        let owned = entry.own(made);
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(held.unwrap(), super::Hold::Ours, "the lock file is seen");
        match owned {
            Err(Refused::Entry(unread)) => {
                assert_eq!(unread.file, copy);
                assert_eq!(unread.error.kind(), ErrorKind::PermissionDenied);
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(fs::read_to_string(&copy).unwrap(), "work");
    }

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
