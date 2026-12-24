//! The write half: every folder and file it touches is reached from the root's handle, one
//! component at a time, following no link, so a write cannot leave the served folder.

use std::fmt;
use std::os::fd::OwnedFd;
use std::sync::Arc;

use rustix::fs::{
    AtFlags, FileType, Mode, OFlags, Stat, fstat, fsync, mkdirat, openat, statat, unlinkat,
};
use rustix::io::Errno;

use super::{FOLDER, OpenRoot, Root};

/// One system call of the write half, as a test hook names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Step {
    /// The open of one folder on the walk, the root's `.` included.
    WalkOpen,
    /// The making of a folder the walk found missing.
    WalkMkdir,
    /// The exclusive open that makes a new file.
    Create,
    /// The write of a new file's bytes.
    Write,
    /// The sync of a new file's bytes.
    SyncFile,
    /// The sync of one folder that gained an entry.
    SyncFolder,
    /// The look at the name before a failed create's file is removed.
    Lookup,
    /// The removal of a failed create's file.
    Unlink,
    /// The exclusive open that makes a replace's temporary file.
    TempCreate,
    /// The write of a temporary file's bytes.
    TempWrite,
    /// The change of a temporary file's mode to the board's.
    TempChmod,
    /// The sync of a temporary file's bytes.
    TempSync,
    /// The open of the board again, to compare it with what was read.
    Reopen,
    /// The walk from the root's path that confirms a replace's folder is still where the first
    /// one ended.
    InPlace,
    /// The rename of the temporary file over the board.
    Rename,
    /// The walk after a create or a replace that confirms its folder is still where the first
    /// one ended.
    Confirm,
}

/// The hook run before each write step: it may block, act, or answer an errno that fails the
/// step in place of the call. Without one every step runs.
#[derive(Clone, Default)]
pub(crate) struct Steps(Option<Arc<dyn Fn(Step) -> Option<i32> + Send + Sync>>);

impl fmt::Debug for Steps {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Steps")
    }
}

impl Steps {
    /// Steps that run `hook` before each system call.
    pub(crate) fn new(hook: impl Fn(Step) -> Option<i32> + Send + Sync + 'static) -> Self {
        Steps(Some(Arc::new(hook)))
    }

    /// Runs the hook, which may block; `Some(raw)` is `Err(Errno::from_raw_os_error(raw))`.
    fn at(&self, step: Step) -> rustix::io::Result<()> {
        match self.0.as_ref().and_then(|hook| hook(step)) {
            Some(raw) => Err(Errno::from_raw_os_error(raw)),
            None => Ok(()),
        }
    }
}

/// What kind of failure an errno is, as a tool answer names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Class {
    /// No permission, or a read-only file system.
    Denied,
    /// The disk or the quota is full.
    NoSpace,
    /// Anything else.
    Io,
}

impl Class {
    /// The class of `errno`.
    pub(crate) fn of(errno: Errno) -> Class {
        match errno {
            Errno::ACCESS | Errno::PERM | Errno::ROFS => Class::Denied,
            Errno::NOSPC | Errno::DQUOT => Class::NoSpace,
            _ => Class::Io,
        }
    }

    /// The class as a tool answer names it.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Class::Denied => "denied",
            Class::NoSpace => "no_space",
            Class::Io => "io",
        }
    }
}

/// Why a walk or a create was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// A folder is missing, is a link or is not a folder.
    NotFound,
    /// Something is at the name already.
    Exists,
    /// The file system calls a name too long.
    NameTooLong,
    /// Any other failure, by class.
    Failed(Class),
}

/// What the walk does with a folder that is not there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Missing {
    /// Makes it.
    Make,
    /// Refuses the walk as `NotFound`.
    Refuse,
}

/// The folder a walk ended in, and a handle on every folder it made an entry in.
#[derive(Debug)]
pub(crate) struct Parent {
    handle: OwnedFd,
    stat: Stat,
    gained: Vec<OwnedFd>,
    steps: Steps,
}

/// The file a create made: which inode it is, and whether every folder sync succeeded.
#[derive(Debug)]
pub(crate) struct Made {
    stat: Stat,
    pub(crate) confirmed: bool,
}

/// What became of the file a failed create made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Removal {
    /// It was removed.
    Removed,
    /// Something else is at the name now, or nothing, and it was left.
    NotOurs,
    /// The look or the removal failed, and the file may be left.
    Failed,
}

/// A create that made no board. `removal` is `None` when no file was made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NotMade {
    pub(crate) why: Refused,
    pub(crate) removal: Option<Removal>,
}

/// The mode a made folder asks for; the umask narrows it.
const FOLDER_MODE: Mode = Mode::from_raw_mode(0o777);

/// The mode a made file asks for; the umask narrows it.
const FILE_MODE: Mode = Mode::from_raw_mode(0o666);

/// How a new file is made: only if nothing is at the name, a link there included.
const CREATE: OFlags = OFlags::WRONLY
    .union(OFlags::CREATE)
    .union(OFlags::EXCL)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

/// How many `..` hops `holds` climbs looking for the root: as deep as `list_boards` reaches.
const HOPS_MAX: usize = 16;

/// Whether two stats name the same file. The field types differ by platform, so no cast.
fn same(a: &Stat, b: &Stat) -> bool {
    a.st_dev == b.st_dev && a.st_ino == b.st_ino
}

/// What a walk answers for `errno`.
fn walk_refused(errno: Errno) -> Refused {
    match errno {
        Errno::NOENT | Errno::NOTDIR | Errno::LOOP => Refused::NotFound,
        Errno::NAMETOOLONG => Refused::NameTooLong,
        _ => Refused::Failed(Class::of(errno)),
    }
}

impl Root {
    /// Whether `folders`, walked from the root's path opened anew, end at the folder `parent`
    /// holds. A root that moved, was replaced or cannot be opened means they do not, as does an
    /// errno the hook answers for `step`.
    pub(crate) fn still_at(&self, folders: &[&str], parent: &Parent, step: Step) -> bool {
        // The hook runs before the open, so a root that moves at `step` is seen.
        parent.steps.at(step).is_ok() && self.open().is_ok_and(|root| root.reaches(folders, parent))
    }
}

impl OpenRoot<'_> {
    /// Walks `folders` down from a fresh handle on the root, one open per component, following
    /// no link. With `Missing::Make` a folder that is not there is made and opened. Each
    /// component must be one checked name: no `/`, `.` or `..`, which `openat` would resolve.
    pub(crate) fn parent(
        &self,
        folders: &[&str],
        missing: Missing,
        steps: &Steps,
    ) -> Result<Parent, Refused> {
        let open = |at: &OwnedFd, name: &str| {
            steps.at(Step::WalkOpen)?;
            openat(at, name, FOLDER, Mode::empty())
        };
        let mut at = open(&self.handle, ".").map_err(walk_refused)?;
        let mut gained = Vec::new();
        for name in folders {
            let found = match open(&at, name) {
                Err(Errno::NOENT) if missing == Missing::Make => {
                    let made = steps
                        .at(Step::WalkMkdir)
                        .and_then(|()| mkdirat(&at, *name, FOLDER_MODE));
                    // A racer that made it first is no error: the open below decides.
                    if let Err(errno) = made
                        && errno != Errno::EXIST
                    {
                        return Err(walk_refused(errno));
                    }
                    let next = open(&at, name).map_err(walk_refused)?;
                    gained.push(std::mem::replace(&mut at, next));
                    continue;
                }
                found => found,
            };
            at = found.map_err(walk_refused)?;
        }
        let stat = fstat(&at).map_err(walk_refused)?;
        Ok(Parent {
            handle: at,
            stat,
            gained,
            steps: steps.clone(),
        })
    }

    /// Whether a second walk of `folders` from this handle ends at the folder `parent` holds; a
    /// move of the root itself is not seen. An errno the hook answers for `step` means it does
    /// not.
    pub(crate) fn still_at(&self, folders: &[&str], parent: &Parent, step: Step) -> bool {
        parent.steps.at(step).is_ok() && self.reaches(folders, parent)
    }

    /// Whether `folders`, walked from this handle, end at the folder `parent` holds.
    fn reaches(&self, folders: &[&str], parent: &Parent) -> bool {
        self.parent(folders, Missing::Refuse, &Steps::default())
            .is_ok_and(|again| same(&again.stat, &parent.stat))
    }

    /// Whether `..` from `parent` reaches the root within `HOPS_MAX` hops. A failed open or
    /// `fstat` on the way counts as not.
    pub(crate) fn holds(&self, parent: &Parent) -> bool {
        let Ok(root) = fstat(&self.handle) else {
            return false;
        };
        if same(&parent.stat, &root) {
            return true;
        }
        let mut at = None::<OwnedFd>;
        for _ in 0..HOPS_MAX {
            let from = at.as_ref().unwrap_or(&parent.handle);
            let Ok(up) = openat(from, "..", FOLDER, Mode::empty()) else {
                return false;
            };
            match fstat(&up) {
                Ok(stat) if same(&stat, &root) => return true,
                Ok(_) => at = Some(up),
                Err(_) => return false,
            }
        }
        false
    }
}

/// Writes all of `bytes`, going on after a short write and retrying an interrupted one.
fn write_all(file: &OwnedFd, mut bytes: &[u8]) -> rustix::io::Result<()> {
    while !bytes.is_empty() {
        match rustix::io::write(file, bytes) {
            Ok(0) => return Err(Errno::IO),
            Ok(n) => bytes = bytes.get(n..).unwrap_or_default(),
            Err(Errno::INTR) => {}
            Err(errno) => return Err(errno),
        }
    }
    Ok(())
}

impl Parent {
    /// Makes `name` in this folder only if nothing is there, writes `bytes` and syncs the file
    /// and every folder that gained an entry. A write or file sync that fails removes the file
    /// again when it is still the one made; a folder sync that fails leaves it, unconfirmed.
    pub(crate) fn create(&self, name: &str, bytes: &[u8]) -> Result<Made, NotMade> {
        let refused = |why| NotMade { why, removal: None };
        let file = self
            .steps
            .at(Step::Create)
            .and_then(|()| openat(&self.handle, name, CREATE, FILE_MODE))
            .map_err(|errno| {
                refused(match errno {
                    Errno::EXIST => Refused::Exists,
                    Errno::NOENT | Errno::NOTDIR => Refused::NotFound,
                    Errno::NAMETOOLONG => Refused::NameTooLong,
                    _ => Refused::Failed(Class::of(errno)),
                })
            })?;
        // Without its inode the file cannot be told from a racer's, so it is left.
        let made = Made {
            stat: fstat(&file).map_err(|errno| NotMade {
                why: Refused::Failed(Class::of(errno)),
                removal: Some(Removal::Failed),
            })?,
            confirmed: false,
        };
        let written = self
            .steps
            .at(Step::Write)
            .and_then(|()| write_all(&file, bytes))
            .and_then(|()| self.steps.at(Step::SyncFile))
            .and_then(|()| fsync(&file));
        drop(file);
        if let Err(errno) = written {
            return Err(NotMade {
                why: Refused::Failed(Class::of(errno)),
                removal: Some(self.remove_made(name, &made)),
            });
        }
        // Every folder is synced even after one fails, so as much as can be is durable.
        let mut synced = true;
        for folder in std::iter::once(&self.handle).chain(&self.gained) {
            synced &= self
                .steps
                .at(Step::SyncFolder)
                .and_then(|()| fsync(folder))
                .is_ok();
        }
        Ok(Made {
            confirmed: synced,
            ..made
        })
    }

    /// Removes `name` only when it is still the regular file `made` names. A file put at the
    /// name between the look and the unlink is removed; nothing narrower is possible here.
    pub(crate) fn remove_made(&self, name: &str, made: &Made) -> Removal {
        let found = self
            .steps
            .at(Step::Lookup)
            .and_then(|()| statat(&self.handle, name, AtFlags::SYMLINK_NOFOLLOW));
        match found {
            Err(Errno::NOENT) => Removal::NotOurs,
            Err(_) => Removal::Failed,
            Ok(stat)
                if !same(&stat, &made.stat)
                    || FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile =>
            {
                Removal::NotOurs
            }
            Ok(_) => match self
                .steps
                .at(Step::Unlink)
                .and_then(|()| unlinkat(&self.handle, name, AtFlags::empty()))
            {
                Ok(()) => Removal::Removed,
                Err(_) => Removal::Failed,
            },
        }
    }
}

mod replace;
pub(crate) use replace::Outcome;
#[cfg(test)]
mod replace_tests;
#[cfg(test)]
mod tests;
