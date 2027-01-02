//! Saving a file atomically, a board or any other bytes: the new content goes to a temp file
//! beside the target and is renamed into place, so a crash or a full disk never leaves half of
//! it.

use std::ffi::OsStr;
use std::fs::{self, File, Metadata};
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use self::folder::Folder;
use super::disk::check_content;
use super::{Board, DiskCheck, DiskStamp, WriteError, write};
use crate::writes::InFlight;

mod folder;

/// Why a file was not saved.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SaveError {
    /// The board cannot be written at all; no file was touched. Only [`save`] and
    /// [`save_expecting`] return it.
    #[error(transparent)]
    Write(#[from] WriteError),
    /// The file system refused a step. The original is untouched and saving again is safe. No temp
    /// file remains, unless the folder was moved or swapped during a save that goes by path: on
    /// Windows, or where the folder may not be opened.
    #[error("cannot save the file: {0}")]
    Io(#[from] std::io::Error),
    /// The path names a directory or anything else but a regular file or a new name, or a link
    /// that cannot be followed (dangling, looping, or through a folder that cannot be searched);
    /// nothing was touched.
    #[error("not a regular file, or a link that cannot be followed")]
    NotAFile,
    /// The caller of [`save_bytes_exact`] called the write off just before the rename. The
    /// original is untouched and the temp file removed, except as [`SaveError::Io`] says.
    #[error("the write was called off before the file was replaced")]
    Withdrawn,
    /// [`save_expecting`] found content in the file that its caller has not seen; the stamp is of
    /// what is there now. Nothing was written. Boxed so this rare refusal does not size every
    /// save's error.
    #[error("the file changed on disk since it was read")]
    Changed(Box<DiskStamp>),
    /// The path given to [`save_expecting`] no longer leads to the file its caller expects.
    /// Nothing was written, there or in the expected file.
    #[error("the path now leads to another file")]
    Moved {
        /// The resolved file the path leads to now.
        now: PathBuf,
        /// What `now` held when the save was refused; None when it was missing or unreadable.
        /// Boxed for the same reason as in [`SaveError::Changed`].
        seen: Option<Box<DiskStamp>>,
    },
    /// [`save_expecting`] could not read the file to compare it. Nothing was written.
    #[error("cannot check the file for outside changes: {0}")]
    Unchecked(#[source] std::io::Error),
}

/// What a guarded save expects to find where it writes.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct Expect<'a> {
    /// The resolved file the path must still lead to.
    pub target: &'a Path,
    /// The content the save may replace in `target`; None when none was seen there.
    pub stamp: Option<&'a DiskStamp>,
    /// The user accepted that `target` cannot be read: write it if it still cannot be. A file
    /// that can be read is compared as always. [`Expect::new`] sets false; callers set the field.
    pub unread_ok: bool,
}

impl<'a> Expect<'a> {
    /// Expects the path to lead to `target`, holding what `stamp` was taken of.
    pub fn new(target: &'a Path, stamp: Option<&'a DiskStamp>) -> Self {
        Self {
            target,
            stamp,
            unread_ok: false,
        }
    }
}

/// What a successful save wrote.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Saved {
    /// The stamp of the file as written.
    pub disk: DiskStamp,
    /// How many bytes were written.
    pub bytes: usize,
    /// The directory sync after the rename failed: the new text is in place but not confirmed
    /// durable. Saving again retries.
    pub unconfirmed: Option<Arc<std::io::Error>>,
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
/// original is never truncated. On failure the original is untouched and the temp file is removed,
/// except as [`SaveError::Io`] says. A failed final directory sync is still a save, reported in
/// [`Saved::unconfirmed`]. On Windows a target with the read-only attribute is refused
/// (`SaveError::Io`, kind `PermissionDenied`) and left untouched; on Unix a read-only file in a
/// writable directory is replaced and keeps its mode.
pub fn save(path: &Path, board: &Board) -> Result<Saved, SaveError> {
    let _write = InFlight::start();
    // Refuse a read-only or oversized board before any file work.
    let text = write(board)?;
    save_bytes_with(path, text.as_bytes(), Folder::sync)
}

/// Writes `board` to `path` as [`save`] does, but only where and over what `expect` names, checked
/// immediately before the rename. A path that leads elsewhere is [`SaveError::Moved`]; content
/// other than the stamped bytes, or any content when no stamp is given, is
/// [`SaveError::Changed`]; a file that cannot be read is [`SaveError::Unchecked`] unless
/// [`Expect::unread_ok`] accepts it. A file that is gone is written again. A path that cannot be
/// resolved fails as it does for [`save`]. In every refusal nothing is replaced and no temp file
/// is left, except as [`SaveError::Io`] says.
pub fn save_expecting(path: &Path, board: &Board, expect: Expect<'_>) -> Result<Saved, SaveError> {
    let _write = InFlight::start();
    // Refuse a read-only or oversized board before any file work.
    let text = write(board)?;
    leads_to(path, expect.target)?;
    // The look that counts is the one beside the rename, so it runs as the last-moment hook
    // and its refusal is kept to explain the withdrawn write.
    let mut refusal = None;
    let placed = place(expect.target, text.as_bytes(), Folder::sync, || {
        refusal = still_expected(path, expect).err();
        refusal.is_none()
    });
    refusal.map_or(placed, Err)
}

/// Refuses as [`SaveError::Moved`] when a save to `path` would no longer write `target`.
fn leads_to(path: &Path, target: &Path) -> Result<(), SaveError> {
    let now = resolve(path)?;
    if now == target {
        Ok(())
    } else {
        Err(moved(path, now))
    }
}

/// The refusal for a path that now leads to `now`, with a stamp of what it holds if it can be
/// read. The stamp resolves the path itself, so its own target is the one that was seen.
fn moved(path: &Path, now: PathBuf) -> SaveError {
    match DiskStamp::of(path) {
        Ok(Some(seen)) => SaveError::Moved {
            now: seen.target().to_path_buf(),
            seen: Some(Box::new(seen)),
        },
        Ok(None) | Err(_) => SaveError::Moved { now, seen: None },
    }
}

/// Whether `path` still leads to the expected file, which is gone or holds what was seen there.
fn still_expected(path: &Path, expect: Expect<'_>) -> Result<(), SaveError> {
    // A gone file compares as missing wherever the path leads, so where it leads is asked first.
    leads_to(path, expect.target)?;
    // The rename replaces the target, so its content is compared, not what the path leads to by
    // now. Without a stamp, whatever is there is content nobody has seen.
    let found = match expect.stamp {
        Some(known) => check_content(expect.target, known),
        None => DiskStamp::of(expect.target)
            .map(|now| now.map_or(DiskCheck::Missing, DiskCheck::Changed)),
    };
    match found {
        Ok(DiskCheck::Same | DiskCheck::Touched(_) | DiskCheck::Missing) => Ok(()),
        // The target may itself have become a link since.
        Ok(DiskCheck::Changed(now)) if now.target() != expect.target => Err(SaveError::Moved {
            now: now.target().to_path_buf(),
            seen: Some(Box::new(now)),
        }),
        Ok(DiskCheck::Changed(now)) => Err(SaveError::Changed(Box::new(now))),
        Err(_) if expect.unread_ok => Ok(()),
        Err(e) => Err(SaveError::Unchecked(e)),
    }
}

/// Writes `bytes` to `path` as [`save`] writes a board: through a synced temp file renamed into
/// place, following links, never truncating the original; a failed directory sync after the
/// rename is reported in [`Saved::unconfirmed`]. It never returns [`SaveError::Write`].
pub fn save_bytes(path: &Path, bytes: &[u8]) -> Result<Saved, SaveError> {
    let _write = InFlight::start();
    save_bytes_with(path, bytes, Folder::sync)
}

/// Writes `bytes` to exactly `target`, an absolute path, as [`save_bytes`] does but following no
/// link: the rename replaces the entry `target` names, so nothing is written through it. A link
/// already there is [`SaveError::NotAFile`]. `still_wanted` runs once the temp file is filled,
/// immediately before the rename; `false` gives [`SaveError::Withdrawn`]. On Unix a parent folder
/// that is itself a link is refused, and a folder moved or swapped during the write is
/// [`SaveError::Io`] of kind [`ErrorKind::NotFound`].
pub fn save_bytes_exact(
    target: &Path,
    bytes: &[u8],
    still_wanted: impl FnOnce() -> bool,
) -> Result<Saved, SaveError> {
    let _write = InFlight::start();
    place(target, bytes, Folder::sync, still_wanted)
}

/// [`save_bytes`] with the directory sync passed in, so a test can make it fail.
fn save_bytes_with(
    path: &Path,
    bytes: &[u8],
    sync: fn(&Folder) -> std::io::Result<()>,
) -> Result<Saved, SaveError> {
    place(&resolve(path)?, bytes, sync, || true)
}

/// The file a save to `path` replaces, links resolved so the rename lands on the real file
/// rather than the link. A link that cannot be followed is [`SaveError::NotAFile`].
fn resolve(path: &Path) -> Result<PathBuf, SaveError> {
    write_target(path).map_err(|e| {
        let dangling = fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink());
        if dangling {
            SaveError::NotAFile
        } else {
            e.into()
        }
    })
}

/// Fills a temp file beside `target`, asks `still_wanted`, and renames it over `target`, which
/// is taken as given: a link there is refused, never followed.
fn place(
    target: &Path,
    bytes: &[u8],
    sync: fn(&Folder) -> std::io::Result<()>,
    still_wanted: impl FnOnce() -> bool,
) -> Result<Saved, SaveError> {
    let (Some(dir), Some(name)) = (target.parent(), target.file_name()) else {
        return Err(SaveError::NotAFile);
    };
    let folder = Folder::open(dir)?;
    // A new file keeps the permissions it is created with; an existing one passes on its own.
    let permissions = folder.permissions(name)?;
    let temp = temp_name(name);
    // A replacement stays private until `fill` gives it the file's own mode, so nobody reads the
    // new text who could not read the old.
    let file = folder.create(&temp, permissions.is_some())?;
    // The rename keeps the temp's inode and mtime, so its metadata already stamps the target.
    let placed = fill(file, bytes, permissions)
        .map_err(SaveError::from)
        .and_then(|meta| {
            if !still_wanted() {
                return Err(SaveError::Withdrawn);
            }
            rename(&folder, &temp, name)?;
            Ok(meta)
        });
    let meta = match placed {
        Ok(meta) => meta,
        Err(e) => {
            let _ = folder.remove(&temp);
            return Err(e);
        }
    };
    // The rename has landed, so a failed sync cannot take the save back; it only leaves it
    // unconfirmed.
    let unconfirmed = sync(&folder).err().map(Arc::new);
    Ok(Saved {
        disk: DiskStamp::new(target.to_path_buf(), &meta, bytes),
        bytes: bytes.len(),
        unconfirmed,
    })
}

/// A fresh `.<name>.<8 base62>.tmp` for a target called `name`.
fn temp_name(name: &OsStr) -> String {
    let suffix: String = std::iter::repeat_with(fastrand::alphanumeric)
        .take(8)
        .collect();
    format!(".{}.{suffix}.tmp", name.to_string_lossy())
}

/// Writes the text, gives the temp the target's permissions if it had any, syncs it to disk and
/// returns its metadata.
fn fill(
    mut file: File,
    bytes: &[u8],
    permissions: Option<fs::Permissions>,
) -> std::io::Result<Metadata> {
    file.write_all(bytes)?;
    #[cfg(test)]
    tests::fault(tests::Step::Write)?;
    if let Some(permissions) = permissions {
        file.set_permissions(permissions)?;
    }
    file.sync_all()?;
    file.metadata()
}

/// Moves the filled temp file over the target `name`.
fn rename(folder: &Folder, temp: &str, name: &OsStr) -> std::io::Result<()> {
    #[cfg(test)]
    tests::fault(tests::Step::Rename)?;
    folder.replace(temp, name)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::fs;
    use std::io::ErrorKind;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::path::Path;
    #[cfg(unix)]
    use std::rc::Rc;

    use super::{
        Expect, Folder, SaveError, save, save_bytes, save_bytes_exact, save_bytes_with,
        save_expecting,
    };
    use crate::board::{
        Board, Boxed, DiskCheck, DiskStamp, Element, ElementId, Kind, Point, Seed, Size, ZKey,
        check, write,
    };
    use crate::writes::started;

    fn one_box() -> Board {
        let mut b = Board::new();
        b.insert(Element::new(
            ElementId::new("a").unwrap(),
            Seed::new(1).unwrap(),
            ZKey::new("a1").unwrap(),
            Kind::Rect(Boxed::new(Point::new(0, 0), Size::new(200, 100))),
        ))
        .unwrap();
        b
    }

    fn seen(stamp: &DiskStamp) -> Expect<'_> {
        Expect::new(stamp.target(), Some(stamp))
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    /// A step of the save that a test can make fail.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(super) enum Step {
        #[cfg(unix)]
        Open,
        Write,
        Rename,
    }

    thread_local! {
        static FAIL_AT: Cell<Option<Step>> = const { Cell::new(None) };
        /// The kind of error the failing step gives.
        static FAIL_AS: Cell<ErrorKind> = const { Cell::new(ErrorKind::Other) };
        /// What another program does once this thread's temp file holds the new text.
        static MEANWHILE: Cell<Option<Box<dyn FnOnce()>>> = const { Cell::new(None) };
    }

    /// Runs what the test planned for the moment after the write, then fails `step` when it
    /// asked for that, so the refusal and cleanup paths run for real.
    pub(super) fn fault(step: Step) -> std::io::Result<()> {
        if step == Step::Write
            && let Some(act) = MEANWHILE.take()
        {
            act();
        }
        if FAIL_AT.get() == Some(step) {
            return Err(std::io::Error::new(FAIL_AS.get(), "injected failure"));
        }
        Ok(())
    }

    /// Saves over an existing file with `step` failing, and checks that only the original stays.
    fn fails_cleanly_at(step: Step) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.board");
        fs::write(&path, "placemat-board version=1\n").unwrap();
        FAIL_AT.set(Some(step));
        let r = save_bytes_with(&path, write(&one_box()).unwrap().as_bytes(), |_| Ok(()));
        FAIL_AT.set(None);
        assert!(matches!(r, Err(SaveError::Io(_))), "{step:?}: {r:?}");
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "placemat-board version=1\n",
            "{step:?}: the original is untouched"
        );
        assert_eq!(
            names(dir.path()),
            ["x.board"],
            "{step:?}: no temp file is left"
        );
    }

    /// A guarded save over a file with `step` failing; `rewritten` first changes the file
    /// behind the stamp's back.
    fn guarded_with_fault(step: Step, rewritten: bool) -> Result<super::Saved, SaveError> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.board");
        let stamp = save(&path, &Board::new()).unwrap().disk;
        if rewritten {
            fs::write(&path, "placemat-board version=1\n// outside\n").unwrap();
        }
        FAIL_AT.set(Some(step));
        let r = save_expecting(&path, &one_box(), seen(&stamp));
        FAIL_AT.set(None);
        assert_eq!(
            names(dir.path()),
            ["x.board"],
            "{step:?}: no temp file is left"
        );
        r
    }

    #[test]
    fn the_content_check_runs_after_the_temp_file_is_filled() {
        // The fill fails first, so the changed file is never looked at.
        let r = guarded_with_fault(Step::Write, true);
        assert!(matches!(r, Err(SaveError::Io(_))), "{r:?}");
    }

    #[test]
    fn the_content_check_runs_before_the_rename_is_tried() {
        // A changed file is refused without reaching the failing rename; an unchanged one
        // passes the check and then meets it.
        let r = guarded_with_fault(Step::Rename, true);
        assert!(matches!(r, Err(SaveError::Changed(_))), "{r:?}");
        let r = guarded_with_fault(Step::Rename, false);
        assert!(matches!(r, Err(SaveError::Io(_))), "{r:?}");
    }

    #[test]
    fn a_change_made_while_the_save_runs_is_refused_and_stays() {
        let outside = "placemat-board version=1\n// outside\n";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.board");
        let stamp = save(&path, &Board::new()).unwrap().disk;
        let other = path.clone();
        MEANWHILE.set(Some(Box::new(move || fs::write(other, outside).unwrap())));
        let r = save_expecting(&path, &one_box(), seen(&stamp));
        assert!(matches!(r, Err(SaveError::Changed(_))), "{r:?}");
        assert_eq!(fs::read_to_string(&path).unwrap(), outside);
        assert_eq!(names(dir.path()), ["x.board"], "no temp file is left");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_moved_while_the_save_runs_is_refused_with_what_it_leads_to() {
        // Also for a file nobody saw and one accepted as unreadable: the target always counts.
        for lenient in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let root = fs::canonicalize(dir.path()).unwrap();
            let (one, two) = (root.join("one.board"), root.join("two.board"));
            let link = root.join("link.board");
            save(&two, &Board::new()).unwrap();
            let stamp = save(&one, &Board::new()).unwrap().disk;
            std::os::unix::fs::symlink(&one, &link).unwrap();
            let (to, at) = (two.clone(), link.clone());
            MEANWHILE.set(Some(Box::new(move || {
                fs::remove_file(&at).unwrap();
                std::os::unix::fs::symlink(&to, &at).unwrap();
            })));
            let mut expect = Expect::new(&one, (!lenient).then_some(&stamp));
            expect.unread_ok = lenient;
            let r = save_expecting(&link, &one_box(), expect);
            let Err(SaveError::Moved {
                now,
                seen: Some(found),
            }) = &r
            else {
                panic!("lenient {lenient}: {r:?}");
            };
            assert_eq!(*now, two);
            assert_eq!(found.target(), two);
            let empty = write(&Board::new()).unwrap();
            assert_eq!(fs::read_to_string(&one).unwrap(), empty);
            assert_eq!(fs::read_to_string(&two).unwrap(), empty);
            assert_eq!(names(&root), ["link.board", "one.board", "two.board"]);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_link_moved_while_the_save_runs_is_refused_though_the_new_folder_is_empty() {
        // The board is missing in the new folder, which alone would be fine to write.
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        let (old, new, link) = (root.join("old"), root.join("new"), root.join("boards"));
        fs::create_dir(&old).unwrap();
        fs::create_dir(&new).unwrap();
        std::os::unix::fs::symlink(&old, &link).unwrap();
        let path = link.join("x.board");
        let stamp = save(&path, &Board::new()).unwrap().disk;
        let (to, at) = (new.clone(), link.clone());
        MEANWHILE.set(Some(Box::new(move || {
            fs::remove_file(&at).unwrap();
            std::os::unix::fs::symlink(&to, &at).unwrap();
        })));
        let r = save_expecting(&path, &one_box(), seen(&stamp));
        assert!(
            matches!(&r, Err(SaveError::Moved { now, seen: None }) if *now == new.join("x.board")),
            "{r:?}"
        );
        assert!(names(&new).is_empty(), "nothing in the new folder");
        assert_eq!(names(&old), ["x.board"], "no temp file is left");
        assert_eq!(
            fs::read_to_string(old.join("x.board")).unwrap(),
            write(&Board::new()).unwrap()
        );
    }

    #[test]
    fn a_failed_write_into_the_temp_file_removes_it() {
        fails_cleanly_at(Step::Write);
    }

    #[test]
    fn a_failed_rename_removes_the_temp_file() {
        fails_cleanly_at(Step::Rename);
    }

    /// Saves through each public function in turn, with `meanwhile` run while its temp file holds
    /// the new text, and has `check` judge the result.
    fn each_save(
        meanwhile: fn(),
        check: impl Fn(&str, std::thread::Result<Result<super::Saved, SaveError>>),
    ) {
        for name in ["save", "save_expecting", "save_bytes", "save_bytes_exact"] {
            let dir = tempfile::tempdir().unwrap();
            let path = fs::canonicalize(dir.path()).unwrap().join("x.board");
            MEANWHILE.set(Some(Box::new(meanwhile)));
            let board = one_box();
            let result = catch_unwind(AssertUnwindSafe(|| match name {
                "save" => save(&path, &board),
                "save_expecting" => save_expecting(&path, &board, Expect::new(&path, None)),
                "save_bytes" => save_bytes(&path, b"new"),
                _ => save_bytes_exact(&path, b"new", || true),
            }));
            assert!(MEANWHILE.take().is_none(), "{name} wrote nothing");
            check(name, result);
            assert_eq!(started::alive(), 0, "{name} is still counted");
        }
    }

    #[test]
    fn every_save_is_counted_as_a_write_until_it_is_done() {
        each_save(
            || assert_eq!(started::alive(), 1, "not counted during the write"),
            |name, result| assert!(matches!(result, Ok(Ok(_))), "{name}: {result:?}"),
        );
    }

    #[test]
    fn a_save_that_fails_is_counted_no_longer() {
        FAIL_AT.set(Some(Step::Rename));
        each_save(
            || {},
            |name, result| assert!(matches!(result, Ok(Err(_))), "{name}: {result:?}"),
        );
        FAIL_AT.set(None);
    }

    #[test]
    fn a_save_that_panics_is_counted_no_longer() {
        each_save(
            || panic!("a planted panic"),
            |name, result| assert!(result.is_err(), "{name} did not panic"),
        );
    }

    fn eio(_folder: &Folder) -> std::io::Result<()> {
        Err(std::io::Error::other("injected EIO"))
    }

    #[test]
    fn a_failed_directory_sync_still_saves_and_says_it_is_unconfirmed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.board");
        fs::write(&path, "placemat-board version=1\n").unwrap();
        let saved = save_bytes_with(&path, write(&one_box()).unwrap().as_bytes(), eio).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            write(&one_box()).unwrap(),
            "the new text is in place"
        );
        assert!(saved.unconfirmed.is_some(), "the sync failure is carried");
        let got = check(&path, &saved.disk).unwrap();
        if cfg!(unix) {
            assert_eq!(got, DiskCheck::Same);
        } else {
            assert!(
                matches!(got, DiskCheck::Same | DiskCheck::Touched(_)),
                "{got:?}"
            );
        }
        assert_eq!(names(dir.path()), ["x.board"], "no temp file is left");
    }

    #[test]
    fn a_failed_directory_sync_after_a_byte_write_is_unconfirmed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.png");
        fs::write(&path, b"old").unwrap();
        let saved = save_bytes_with(&path, b"new bytes", eio).unwrap();
        assert_eq!(
            fs::read(&path).unwrap(),
            b"new bytes",
            "the new bytes are in place"
        );
        assert_eq!(saved.bytes, 9);
        assert!(saved.unconfirmed.is_some(), "the sync failure is carried");
        assert_eq!(names(dir.path()), ["x.png"], "no temp file is left");
    }

    #[test]
    fn a_confirmed_save_has_nothing_unconfirmed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.board");
        let saved =
            save_bytes_with(&path, write(&one_box()).unwrap().as_bytes(), |_| Ok(())).unwrap();
        assert!(saved.unconfirmed.is_none());
        assert_eq!(names(dir.path()), ["x.board"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_write_after_its_folder_moved_leaves_no_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        let (sub, moved) = (dir.path().join("sub"), dir.path().join("moved"));
        fs::create_dir(&sub).unwrap();
        fs::write(sub.join("x.png"), b"old").unwrap();
        let (from, to) = (sub.clone(), moved.clone());
        MEANWHILE.set(Some(Box::new(move || fs::rename(from, to).unwrap())));
        FAIL_AT.set(Some(Step::Write));
        let r = save_bytes_exact(&sub.join("x.png"), b"new", || true);
        FAIL_AT.set(None);
        assert!(matches!(r, Err(SaveError::Io(_))), "{r:?}");
        assert_eq!(names(&moved), ["x.png"], "no temp file is left");
    }

    #[cfg(unix)]
    #[test]
    fn a_board_whose_folder_was_swapped_for_a_copy_is_refused_and_both_stay() {
        // The copy holds the very board that was read, so the content check alone would pass.
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        let (sub, moved) = (root.join("sub"), root.join("moved"));
        fs::create_dir(&sub).unwrap();
        let path = sub.join("x.board");
        let stamp = save(&path, &Board::new()).unwrap().disk;
        let (from, to) = (sub.clone(), moved.clone());
        MEANWHILE.set(Some(Box::new(move || {
            fs::rename(&from, &to).unwrap();
            fs::create_dir(&from).unwrap();
            fs::copy(to.join("x.board"), from.join("x.board")).unwrap();
        })));
        let r = save_expecting(&path, &one_box(), seen(&stamp));
        assert!(
            matches!(&r, Err(SaveError::Io(e)) if e.kind() == ErrorKind::NotFound),
            "{r:?}"
        );
        for folder in [&sub, &moved] {
            assert_eq!(names(folder), ["x.board"], "no temp file is left");
            assert_eq!(
                fs::read_to_string(folder.join("x.board")).unwrap(),
                write(&Board::new()).unwrap()
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_replacement_is_private_until_it_has_the_files_own_mode() {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        for own in [0o600, 0o644] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("x.board");
            fs::write(&path, "placemat-board version=1\n").unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(own)).unwrap();
            let (folder, filled) = (dir.path().to_path_buf(), Rc::new(Cell::new(0)));
            let found = Rc::clone(&filled);
            MEANWHILE.set(Some(Box::new(move || {
                let temp = names(&folder).into_iter().find(|n| n != "x.board").unwrap();
                found.set(mode(&folder.join(temp)));
            })));
            save(&path, &one_box()).unwrap();
            assert_eq!(
                filled.get(),
                0o600,
                "the filled temp file of a {own:o} file"
            );
            assert_eq!(mode(&path), own, "the mode is kept");
        }
    }

    /// Runs `act` with opening the folder failing as `kind`.
    #[cfg(unix)]
    fn unopened<T>(kind: ErrorKind, act: impl FnOnce() -> T) -> T {
        FAIL_AT.set(Some(Step::Open));
        FAIL_AS.set(kind);
        let done = act();
        FAIL_AT.set(None);
        FAIL_AS.set(ErrorKind::Other);
        done
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_may_not_be_opened_still_takes_a_save_through_a_private_temp_file() {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.board");
        fs::write(&path, "placemat-board version=1\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        let (folder, filled) = (dir.path().to_path_buf(), Rc::new(Cell::new(0)));
        let found = Rc::clone(&filled);
        MEANWHILE.set(Some(Box::new(move || {
            let temp = names(&folder).into_iter().find(|n| n != "x.board").unwrap();
            found.set(mode(&folder.join(temp)));
        })));
        let saved = unopened(ErrorKind::PermissionDenied, || save(&path, &one_box())).unwrap();
        assert!(saved.unconfirmed.is_none(), "the folder is synced");
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            write(&one_box()).unwrap()
        );
        assert_eq!(filled.get(), 0o600, "the filled temp file");
        assert_eq!(mode(&path), 0o640, "the mode is kept");
        assert_eq!(names(dir.path()), ["x.board"], "no temp file is left");
    }

    #[cfg(unix)]
    #[test]
    fn a_new_file_in_a_folder_that_may_not_be_opened_gets_the_mode_any_new_file_gets() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let mode = |name: &str| {
            let meta = fs::metadata(dir.path().join(name)).unwrap();
            meta.permissions().mode() & 0o7777
        };
        fs::write(dir.path().join("plain"), b"").unwrap();
        let path = dir.path().join("new.board");
        unopened(ErrorKind::PermissionDenied, || save(&path, &one_box())).unwrap();
        assert_eq!(mode("new.board"), mode("plain"));
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_folder_that_may_not_be_opened_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let (real, link) = (dir.path().join("real"), dir.path().join("link"));
        fs::create_dir(&real).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let r = unopened(ErrorKind::PermissionDenied, || {
            save_bytes_exact(&link.join("x.png"), b"png", || true)
        });
        assert!(
            matches!(&r, Err(SaveError::Io(e)) if e.kind() == ErrorKind::PermissionDenied),
            "{r:?}"
        );
        assert!(names(&real).is_empty(), "nothing went through the link");
    }

    #[cfg(unix)]
    #[test]
    fn a_change_is_still_refused_in_a_folder_that_may_not_be_opened() {
        let outside = "placemat-board version=1\n// outside\n";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.board");
        let stamp = save(&path, &Board::new()).unwrap().disk;
        let other = path.clone();
        MEANWHILE.set(Some(Box::new(move || fs::write(other, outside).unwrap())));
        let r = unopened(ErrorKind::PermissionDenied, || {
            save_expecting(&path, &one_box(), seen(&stamp))
        });
        assert!(matches!(r, Err(SaveError::Changed(_))), "{r:?}");
        assert_eq!(fs::read_to_string(&path).unwrap(), outside);
        assert_eq!(names(dir.path()), ["x.board"], "no temp file is left");
    }

    #[cfg(unix)]
    #[test]
    fn only_a_denied_open_falls_back_to_paths() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.png");
        fs::write(&path, b"old").unwrap();
        let r = unopened(ErrorKind::NotFound, || {
            save_bytes_exact(&path, b"new", || true)
        });
        assert!(
            matches!(&r, Err(SaveError::Io(e)) if e.kind() == ErrorKind::NotFound),
            "{r:?}"
        );
        assert_eq!(fs::read(&path).unwrap(), b"old");
        assert_eq!(names(dir.path()), ["x.png"]);
    }

    // Nothing holds the folder there: its open temp file does, until just before the rename.
    #[cfg(windows)]
    #[test]
    fn a_folder_cannot_be_moved_while_its_temp_file_is_filled() {
        let dir = tempfile::tempdir().unwrap();
        let (sub, moved) = (dir.path().join("sub"), dir.path().join("moved"));
        fs::create_dir(&sub).unwrap();
        let (from, to) = (sub.clone(), moved.clone());
        MEANWHILE.set(Some(Box::new(move || {
            assert!(fs::rename(from, to).is_err(), "the folder was moved");
        })));
        save(&sub.join("x.board"), &one_box()).unwrap();
        assert_eq!(names(&sub), ["x.board"]);
        assert!(!moved.exists());
    }
}
