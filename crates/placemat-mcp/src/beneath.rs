//! Opening what lies under the served folder. Confinement resolves a path first and the open
//! comes later, so the open walks down from a handle on the root and follows no link.

#[cfg(not(any(unix, windows)))]
compile_error!("placemat-mcp opens beneath the root on Unix and Windows only");

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(all(test, windows))]
pub(crate) use windows::fixture;
// The module is Windows-only inside; a plain `cfg(test)` is what clippy's test allowances see.
#[cfg(test)]
mod tests;

#[cfg(unix)]
pub use unix::Step as WriteStep;
#[cfg(unix)]
pub(crate) use unix::{Missing, OpenRoot, Outcome, Refused, Removal, Root, Steps};
#[cfg(windows)]
pub(crate) use windows::{OpenRoot, Root};

/// A folder entry worth keeping: a board with its length, or a folder to look into.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Kept {
    Board(u64),
    Folder,
}
