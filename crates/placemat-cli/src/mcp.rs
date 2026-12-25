//! Which folder `placemat mcp` agrees to serve, and what it says when it refuses one.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// Why a folder is not served.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum RootRefusal {
    /// The path does not resolve.
    Missing,
    /// The path names something other than a folder.
    NotAFolder,
    /// The top of a file system, which has no parent.
    TooBroad,
    /// The user's home folder.
    Home,
    /// A folder the user's home folder lies beneath.
    ContainsHome,
}

impl RootRefusal {
    /// The text after `placemat: `; `arg` is quoted as typed, with Debug escaping.
    pub fn describe(self, arg: &OsStr) -> String {
        match self {
            Self::Missing => format!("no such folder {arg:?}"),
            Self::NotAFolder => {
                format!("{arg:?} is not a folder; mcp serves the boards under one folder")
            }
            Self::TooBroad => {
                format!("{arg:?} is a whole file system; name a folder inside it")
            }
            Self::Home => format!("{arg:?} is your home folder; name a folder inside it"),
            Self::ContainsHome => {
                format!("{arg:?} contains your home folder; name a folder inside it")
            }
        }
    }
}

/// The canonical folder `arg` names. Refused: a path that does not resolve (`Missing`), one
/// that is not a folder, one with no parent (`TooBroad`), and one equal to `home` (`Home`) or
/// above it (`ContainsHome`) once that is canonical too; a `home` that is `None` or does not
/// resolve refuses nothing.
pub fn resolve_root(arg: &OsStr, home: Option<&Path>) -> Result<PathBuf, RootRefusal> {
    // Links are resolved before any rule is applied, so a link cannot hide the home folder or
    // the top of a file system behind another name.
    let root = std::fs::canonicalize(arg).map_err(|_| RootRefusal::Missing)?;
    if !root.is_dir() {
        return Err(RootRefusal::NotAFolder);
    }
    if root.parent().is_none() {
        return Err(RootRefusal::TooBroad);
    }
    match home.and_then(|home| std::fs::canonicalize(home).ok()) {
        Some(home) if home == root => Err(RootRefusal::Home),
        Some(home) if home.starts_with(&root) => Err(RootRefusal::ContainsHome),
        _ => Ok(root),
    }
}
