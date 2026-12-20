//! Path confinement: the form rules every input path must pass, and its resolution to a file
//! that lies inside the root and passes them again once links are followed.

use std::path::{Component, Path, PathBuf};

use placemat_core::board::is_windows_reserved;

use crate::error::ToolError;

/// A board path that passed confinement.
pub(crate) struct Confined {
    /// The canonical path, for opening; it never leaves the server.
    pub(crate) abs: PathBuf,
    /// The canonical path relative to the root, with `/` separators.
    pub(crate) rel: String,
}

/// The form rules for one component: not empty, `.` or `..`; no leading `.`; no `:`, `\` or NUL;
/// no trailing `.` or space; not `board::is_windows_reserved`. The same on every platform.
pub(crate) fn component_ok(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && !name.contains([':', '\\', '\0'])
        && !name.ends_with(['.', ' '])
        && !is_windows_reserved(name)
}

/// Whether `components` are a well-formed board path: each passes [`component_ok`] and the last
/// ends in `.board`, ASCII case ignored.
fn board_form_ok(components: &[&str]) -> bool {
    let suffix = b".board";
    let board = components.last().is_some_and(|last| {
        let bytes = last.as_bytes();
        bytes.len() >= suffix.len()
            && bytes[bytes.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
    });
    board && components.iter().all(|c| component_ok(c))
}

/// Steps 1 and 2 of the spec's "Paths and confinement" for a board path.
pub(crate) fn confine_board(root: &Path, input: &str) -> Result<Confined, ToolError> {
    // Splitting a leading `/` yields an empty first component, so the form check refuses it.
    let components: Vec<&str> = input.split('/').collect();
    if !board_form_ok(&components) {
        return Err(ToolError::InvalidPath);
    }
    let joined: PathBuf = components.iter().fold(root.to_path_buf(), |p, c| p.join(c));
    // Links are followed here, so the target must lie under the root and pass the form again.
    let abs = std::fs::canonicalize(joined).map_err(|_| ToolError::NotFound)?;
    let inside = abs.strip_prefix(root).map_err(|_| ToolError::NotFound)?;
    let resolved = inside
        .components()
        .map(|c| match c {
            Component::Normal(name) => name.to_str(),
            Component::Prefix(_)
            | Component::RootDir
            | Component::CurDir
            | Component::ParentDir => None,
        })
        .collect::<Option<Vec<&str>>>()
        .ok_or(ToolError::NotFound)?;
    if !board_form_ok(&resolved) {
        return Err(ToolError::NotFound);
    }
    let rel = resolved.join("/");
    Ok(Confined { abs, rel })
}

/// Whether two metadata name one file: the same device and inode.
#[cfg(unix)]
pub(crate) fn same_file(before: &std::fs::Metadata, opened: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    (before.dev(), before.ino()) == (opened.dev(), opened.ino())
}

// Two attributes, not `all(test, unix)`: clippy's allow-unwrap-in-tests matches only `cfg(test)`.
#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::same_file;

    #[test]
    fn a_swapped_file_is_another_identity() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a.board"), dir.path().join("b.board"));
        std::fs::write(&a, "x").unwrap();
        std::fs::write(&b, "x").unwrap();
        let before = std::fs::metadata(&a).unwrap();
        assert!(
            same_file(&before, &std::fs::metadata(&a).unwrap()),
            "one file"
        );
        assert!(
            !same_file(&before, &std::fs::metadata(&b).unwrap()),
            "two files"
        );
        // Renamed over it: the same name and the same bytes, another file.
        std::fs::rename(&b, &a).unwrap();
        assert!(
            !same_file(&before, &std::fs::metadata(&a).unwrap()),
            "replaced"
        );
    }
}
