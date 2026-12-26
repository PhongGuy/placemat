//! Private copies of unsaved boards, kept outside the repository so that work outlives a crash
//! or a session that ends. A copy is the board's normal text plus one comment line that says
//! where it came from.

use std::ffi::OsString;
use std::path::PathBuf;

use crate::board::DiskStamp;
use crate::update::Os;

mod entry;
mod found;
mod keeper;
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the file a copy names is not used until a copy can be restored"
    )
)]
mod line;

pub use found::{Found, scan};
pub use keeper::{Keeper, Status, Stuck};

/// The recovery folder for `os`, from its environment variables and the home folder. `None`
/// when they name no absolute folder to put it in. Touches no file.
pub fn folder(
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
    Some(base?.join("dev.placemat.app").join("recovery"))
}

/// Where a copied board came from. The default is a board that never had a file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Origin {
    /// The file name to show for the board.
    pub name: Option<String>,
    /// The board's file, absolute.
    pub path: Option<PathBuf>,
    /// What that file held when Placemat last read, wrote or accepted it.
    pub base: Option<DiskStamp>,
}

impl Origin {
    /// The origin of a board that lives in the file `path` and was last seen as `base`. The name
    /// is the file's name, lossily; a relative path is made absolute, links unresolved.
    pub fn of_file(path: PathBuf, base: DiskStamp) -> Self {
        Self {
            name: path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned()),
            path: Some(std::path::absolute(&path).unwrap_or(path)),
            base: Some(base),
        }
    }
}
