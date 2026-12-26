//! What an install looked like at one moment, to tell later whether something replaced it.

use super::InstallKind;

/// An install as it was when looked at. Pass the look from launch to [`super::install`], which
/// leaves an install that has been replaced since.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed(Option<Identity>);

/// Which file or directory is in place and, for a single file, what was last written to it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Identity {
    device: u64,
    inode: u64,
    written: Option<Written>,
}

/// The length and modification time of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Written {
    length: u64,
    seconds: i64,
    nanoseconds: i64,
}

impl Installed {
    /// Looks at what `kind` has installed now. A look that fails, and a kind the updater does
    /// not swap itself, records nothing, and such an install never counts as replaced.
    pub fn look(kind: &InstallKind) -> Installed {
        Installed(identity(kind))
    }

    /// Whether `kind`'s install is another one than at this look. False when either look failed.
    pub(super) fn replaced(&self, kind: &InstallKind) -> bool {
        match (&self.0, identity(kind)) {
            (Some(then), Some(now)) => *then != now,
            (None, _) | (_, None) => false,
        }
    }
}

#[cfg(unix)]
fn identity(kind: &InstallKind) -> Option<Identity> {
    use std::os::unix::fs::MetadataExt as _;
    // A file can be written over in place, which keeps its inode. A bundle is only ever swapped
    // whole, and its folder's own time also moves when something merely adds a file to it.
    let (path, single_file) = match kind {
        InstallKind::AppImage(target) => (target, true),
        InstallKind::MacApp(bundle) => (bundle, false),
        InstallKind::WindowsNsis | InstallKind::NotOwned(_) => return None,
    };
    let meta = std::fs::metadata(path).ok()?;
    Some(Identity {
        device: meta.dev(),
        inode: meta.ino(),
        written: single_file.then(|| Written {
            length: meta.len(),
            seconds: meta.mtime(),
            nanoseconds: meta.mtime_nsec(),
        }),
    })
}

/// Off Unix nothing is swapped here: the Windows setup does its own replacing.
#[cfg(not(unix))]
fn identity(_kind: &InstallKind) -> Option<Identity> {
    None
}
