//! The write half: every folder and file it touches is reached from the root's handle, one
//! component at a time, following no link, so a write cannot leave the served folder.

use std::fmt;
use std::os::fd::OwnedFd;
use std::sync::Arc;

use rustix::fs::{Mode, Stat, fstat, mkdirat, openat};
use rustix::io::Errno;

use super::{FOLDER, OpenRoot};

/// One system call of the write half, as a test hook names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Step {
    /// The open of one folder on the walk, the root's `.` included.
    WalkOpen,
    /// The making of a folder the walk found missing.
    WalkMkdir,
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
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the hidden step-hook setter, Task 7")
    )]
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
}

/// Why a walk or a create was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// A folder is missing, is a link or is not a folder.
    NotFound,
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
}

/// The mode a made folder asks for; the umask narrows it.
const FOLDER_MODE: Mode = Mode::from_raw_mode(0o777);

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

impl OpenRoot<'_> {
    /// Walks `folders` down from a fresh handle on the root, one open per component, following
    /// no link. With `Missing::Make` a folder that is not there is made and opened.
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
        })
    }
}

#[cfg(test)]
mod tests;
