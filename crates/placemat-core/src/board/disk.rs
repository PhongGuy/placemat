//! What a board file looked like on disk when Placemat last read or wrote it, so a later look
//! can tell whether something else has changed it since.

use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use sha2::{Digest as _, Sha256};

/// A board file's identity and content at one moment: the resolved file, its size, mtime and
/// (on Unix) inode, and the SHA-256 of its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct DiskStamp {
    target: PathBuf,
    len: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    ino: u64,
    hash: [u8; 32],
}

impl DiskStamp {
    /// The resolved file the stamp describes, symlinks followed.
    pub fn target(&self) -> &Path {
        &self.target
    }

    /// Stamps `target` from the metadata of a handle on it and the bytes it holds.
    pub(crate) fn new(target: PathBuf, meta: &Metadata, bytes: &[u8]) -> Self {
        Self {
            target,
            len: meta.len(),
            modified: meta.modified().ok(),
            #[cfg(unix)]
            ino: std::os::unix::fs::MetadataExt::ino(meta),
            hash: Sha256::digest(bytes).into(),
        }
    }
}
