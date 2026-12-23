//! Opening what lies under the served folder. Confinement resolves a path first and the open
//! comes later, so on Unix the open walks down from a handle on the root and follows no link.

#[cfg(not(unix))]
mod by_path;
#[cfg(unix)]
mod unix;
// Built and unit-tested beside `by_path` until it takes over the surface.
#[cfg(windows)]
#[allow(dead_code)]
mod windows;

#[cfg(all(test, windows))]
pub(crate) use windows::fixture;
// The module is Windows-only inside; a plain `cfg(test)` is what clippy's test allowances see.
#[cfg(test)]
mod tests;

#[cfg(not(unix))]
pub(crate) use by_path::{OpenRoot, Root};
#[cfg(unix)]
pub use unix::Step as WriteStep;
#[cfg(unix)]
pub(crate) use unix::{Missing, OpenRoot, Outcome, Refused, Removal, Root, Steps};

/// A folder entry worth keeping: a board with its length, or a folder to look into.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Kept {
    Board(u64),
    Folder,
}
