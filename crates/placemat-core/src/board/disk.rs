//! What a board file looked like on disk when Placemat last read or wrote it, so a later look
//! can tell whether something else has changed it since.

use std::fs::{File, Metadata};
use std::io::{ErrorKind, Read as _};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use sha2::{Digest as _, Sha256};

use super::{LIMITS, write_target};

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

    /// The revision of the bytes this stamp was taken of (the bytes that were loaded or
    /// written): the first 16 hex digits, lowercase, of their SHA-256. It says nothing about
    /// what the file holds now.
    pub fn revision(&self) -> String {
        hex::encode(&self.hash[..8])
    }

    /// The whole SHA-256 of the same bytes: 64 lowercase hex digits, of which
    /// [`revision`](Self::revision) is the first 16.
    pub fn sha256(&self) -> String {
        hex::encode(self.hash)
    }

    /// The file's whole size, which can be more than the capped read that was hashed.
    pub(crate) fn size(&self) -> u64 {
        self.len
    }

    /// Stamps the file a save to `path` would write, reading at most one byte past
    /// [`LIMITS`]`.hard_bytes`. `None` when it is missing or not a regular file.
    pub(crate) fn of(path: &Path) -> std::io::Result<Option<Self>> {
        open_target(path)?.map(Opened::stamp).transpose()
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

/// The file a save would write, opened but not yet read.
struct Opened {
    target: PathBuf,
    file: File,
    meta: Metadata,
}

impl Opened {
    /// Reads and hashes the file.
    fn stamp(self) -> std::io::Result<DiskStamp> {
        // Reading one byte past the cap keeps a grown file distinct from its capped prefix.
        let cap = u64::try_from(LIMITS.hard_bytes)
            .unwrap_or(u64::MAX)
            .saturating_add(1);
        let mut bytes = Vec::new();
        self.file.take(cap).read_to_end(&mut bytes)?;
        Ok(DiskStamp::new(self.target, &self.meta, &bytes))
    }
}

/// Resolves `path` as a save would and opens what is there. `None` when it is missing or not a
/// regular file.
fn open_target(path: &Path) -> std::io::Result<Option<Opened>> {
    let opened = write_target(path).and_then(|target| {
        let opened = crate::fsx::open_regular(&target)?;
        Ok(opened.map(|(file, meta)| Opened { target, file, meta }))
    });
    match opened {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        opened => opened,
    }
}

/// How a board file compares with the stamp Placemat last took of it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum DiskCheck {
    /// The same file, size, mtime and (on Unix) inode: nothing has touched it.
    Same,
    /// Its metadata moved but the bytes and target did not; the new stamp can be adopted.
    Touched(DiskStamp),
    /// Its bytes or the file it resolves to differ; the stamp of what is there now.
    Changed(DiskStamp),
    /// It no longer exists or is no longer a regular file.
    Missing,
}

/// Compares the file a save to `path` would write against `known`. Metadata equal to the stamp
/// is [`DiskCheck::Same`] without reading; otherwise up to one byte past [`LIMITS`]`.hard_bytes`
/// is read and hashed. Fails on I/O errors other than the file being gone.
pub fn check(path: &Path, known: &DiskStamp) -> std::io::Result<DiskCheck> {
    compare(path, known, true)
}

/// [`check`] without its metadata shortcut: the file is always read (to one byte past the cap)
/// and hashed. `Same` when the metadata matches too, `Touched` when only the bytes and target
/// do, else `Changed` or `Missing`.
pub(crate) fn check_content(path: &Path, known: &DiskStamp) -> std::io::Result<DiskCheck> {
    compare(path, known, false)
}

/// The one comparison behind [`check`] and [`check_content`]. `trust_metadata` lets metadata
/// equal to the stamp answer `Same` without the read.
fn compare(path: &Path, known: &DiskStamp, trust_metadata: bool) -> std::io::Result<DiskCheck> {
    let Some(opened) = open_target(path)? else {
        return Ok(DiskCheck::Missing);
    };
    let untouched = opened.target == known.target && same_metadata(&opened.meta, known);
    if untouched && trust_metadata {
        return Ok(DiskCheck::Same);
    }
    let new = opened.stamp()?;
    if new.hash != known.hash || new.target != known.target || new.len != known.len {
        Ok(DiskCheck::Changed(new))
    } else if untouched {
        Ok(DiskCheck::Same)
    } else {
        Ok(DiskCheck::Touched(new))
    }
}

/// Whether the opened handle's size, mtime and (on Unix) inode all match the stamp.
fn same_metadata(meta: &Metadata, known: &DiskStamp) -> bool {
    #[cfg(unix)]
    let same_ino = std::os::unix::fs::MetadataExt::ino(meta) == known.ino;
    #[cfg(not(unix))]
    let same_ino = true;
    same_ino && meta.len() == known.len && meta.modified().ok() == known.modified
}
