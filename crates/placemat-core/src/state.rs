//! The app's own state folder, which holds what must outlive a run but belongs in no repository.

use std::ffi::OsString;
use std::path::PathBuf;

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
