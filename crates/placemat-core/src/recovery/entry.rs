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

/// Makes the lock file `path`, which must not be there.
fn make_lock(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    // Writable, since an exclusive lock on NFS needs it.
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

/// Opens the lock file `path`, or makes it; the flag says that this call made it. `None` when
/// something else is in its place or it is gone. Any other failure is an error, also that of
/// Windows for a file that is being deleted: whether work is at stake is for the caller to see.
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
        let opened = fs::symlink_metadata(path).and_then(|meta| {
            let file = meta.is_file();
            file.then(|| OpenOptions::new().read(true).write(true).open(path))
                .transpose()
        });
        match opened {
            Ok(lock) => return Ok(lock.map(|lock| (lock, false))),
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(None)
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

/// Whether the entry `nonce` in `folder` has a temp file, or anything in its copy's place.
fn has_work(folder: &Path, nonce: &str) -> io::Result<bool> {
    // Temp files first, as one may be renamed to be the copy between the two looks.
    if !temps_of(folder, nonce)?.is_empty() {
        return Ok(true);
    }
    match fs::symlink_metadata(folder.join(format!("{nonce}.board"))) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// What a claim comes to when `e` kept it from the entry's lock file: `None` if the entry has no
/// work, else, or when that cannot be told, `e`.
fn skip_empty<T>(folder: &Path, nonce: &str, e: io::Error) -> io::Result<Option<T>> {
    // An owner removes its lock file last, and Windows refuses access to it meanwhile. Nothing is
    // left to offer by then, while work must not be passed over without a word.
    match has_work(folder, nonce) {
        Ok(false) => Ok(None),
        Ok(true) | Err(_) => Err(e),
    }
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
    /// failure can leave lock files, its last one or ones that a scan held at that moment; a later
    /// scan clears them.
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

    /// Takes the entry `nonce` of `folder` if no process owns it and it holds a copy or a temp
    /// file. A lock file with neither is removed once it is a minute old, or if this call made it,
    /// and one that cannot be opened is an error only beside a copy or a temp file.
    pub(super) fn claim(folder: &Path, nonce: &str) -> io::Result<Option<Self>> {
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
    fn own(self, made: bool) -> io::Result<Option<Self>> {
        match taken(self.lock.try_lock()) {
            Ok(true) => {}
            Ok(false) => return Ok(None),
            Err(e) => {
                if made {
                    let _ = fs::remove_file(self.lock_file());
                }
                return Err(e);
            }
        }
        // Before the lock was ours the file could be removed, and made again by a new owner.
        let hold = self
            .hold()
            .map(Some)
            .or_else(|e| skip_empty(&self.folder, &self.nonce, e))?;
        if hold != Some(Hold::Ours) {
            return Ok(None);
        }
        // Only now is what the folder holds settled: the owner may have removed the entry since it
        // was listed.
        if has_work(&self.folder, &self.nonce)? {
            return Ok(Some(self));
        }
        // A young lock file may be one whose maker is about to lock it. One made here is not: an
        // entry seen gone stays gone.
        if made || aged(&self.lock.metadata()?) {
            let _ = fs::remove_file(self.lock_file());
        }
        Ok(None)
    }

    /// The entry's temp files; none when the folder is gone.
    pub(super) fn temps(&self) -> io::Result<Vec<PathBuf>> {
        temps_of(&self.folder, &self.nonce)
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
        if has_work(&self.folder, &self.nonce)? {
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
    use std::path::Path;
    use std::time::{Duration, SystemTime};

    use super::{Entry, nonce_of, open_lock, taken};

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

    #[cfg(unix)]
    #[test]
    fn a_link_or_folder_in_the_lock_files_place_is_not_followed_or_removed() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(format!("{NONCE}.board")), "work").unwrap();
        fs::write(dir.path().join("mine"), "mine").unwrap();
        let lock = dir.path().join(format!("{NONCE}.lock"));
        std::os::unix::fs::symlink(dir.path().join("mine"), &lock).unwrap();
        assert!(Entry::claim(dir.path(), NONCE).unwrap().is_none(), "link");
        assert!(lock.is_symlink(), "the link is gone");
        fs::remove_file(&lock).unwrap();
        fs::create_dir(&lock).unwrap();
        assert!(Entry::claim(dir.path(), NONCE).unwrap().is_none(), "folder");
        assert!(lock.is_dir(), "the folder is gone");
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
