//! The release notes the manifest lists for an offered release.

/// The largest notes file any manifest may list, in bytes.
pub const NOTES_CAP: u64 = 48 * 1024;

/// Where the offered release's notes.json lives, and its exact size and digest.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotesAsset {
    pub(crate) url: String,
    pub(crate) size: u64,
    pub(crate) sha256: String,
}

impl NotesAsset {
    /// Where notes.json downloads from.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Its size in bytes, at most [`NOTES_CAP`].
    pub fn size(&self) -> u64 {
        self.size
    }

    /// Its SHA-256, 64 lowercase hex characters.
    pub fn sha256(&self) -> &str {
        &self.sha256
    }
}
