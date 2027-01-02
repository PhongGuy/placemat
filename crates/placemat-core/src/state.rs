//! The app's own state folder, which holds what must outlive a run but belongs in no repository.

use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use crate::update::Os;

/// The state folder for `os`, from its environment variables and the home folder. `None` when
/// they name no absolute folder to put it in. Touches no file.
pub(crate) fn folder(
    os: Os,
    var: impl Fn(&str) -> Option<OsString>,
    home: Option<PathBuf>,
) -> Option<PathBuf> {
    // An empty or relative value is treated as unset: what it means depends on where the app was
    // started, so a later run would look elsewhere.
    let var = |name| var(name).map(PathBuf::from).filter(|p| p.is_absolute());
    let home = home.filter(|p| p.is_absolute());
    let base = match os {
        Os::Linux => var("XDG_STATE_HOME").or_else(|| Some(home?.join(".local/state"))),
        Os::Macos => Some(home?.join("Library/Application Support")),
        Os::Windows => var("LOCALAPPDATA"),
    };
    Some(base?.join("dev.placemat.app"))
}

/// Makes the private folder `folder`, or checks that what is there is a real folder and closes it
/// to other users. An error calls it the `what` folder.
pub(crate) fn prepare(folder: &Path, what: &str) -> io::Result<()> {
    if usable(folder, what)? {
        return close(folder);
    }
    let mut builder = DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(folder)
}

/// Whether `folder` is there: `false` when nothing is, an error when it is not a real folder. The
/// error calls it the `what` folder.
pub(crate) fn usable(folder: &Path, what: &str) -> io::Result<bool> {
    // Not followed: a link could send private files to a folder someone else reads.
    match fs::symlink_metadata(folder) {
        Ok(meta) if meta.is_dir() => Ok(true),
        Ok(_) => Err(io::Error::new(
            ErrorKind::NotADirectory,
            format!("the {what} folder's place is taken by a file or a link"),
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

/// Removes the file `path`; one that is not there is no error.
pub(crate) fn remove_file(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}
