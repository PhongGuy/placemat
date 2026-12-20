//! Opening a board file from disk within [`LIMITS`], refusing anything but a regular file.

use std::fs::{File, Metadata};
use std::io::Read;
use std::path::Path;

use super::load::{SNIFF_BYTES, newer_than_build};
use super::{DiskStamp, LIMITS, LoadError, Loaded, load};

/// Why a board file could not be opened.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum OpenError {
    /// The path is a directory, FIFO, device or anything else but a regular file.
    #[error("not a regular file")]
    NotAFile,
    /// The file is longer than [`LIMITS`]`.hard_bytes`.
    #[error("board is over the 16 MiB limit")]
    TooLarge,
    /// The file could not be read.
    #[error("cannot read the board: {0}")]
    Io(#[from] std::io::Error),
    /// The bytes are not a board the loader accepts.
    #[error(transparent)]
    Load(#[from] LoadError),
}

/// Reads and loads the board at `path`, following symlinks. Refuses a path that is not a regular
/// file, before or after opening it, and a board over [`LIMITS`]`.hard_bytes` whether that shows
/// in its metadata or only while reading; fails on I/O or load errors. A file over the cap whose
/// header names a newer version is `OpenError::Load(LoadError::Newer)`.
pub fn read_file(path: &Path) -> Result<Loaded, OpenError> {
    Ok(read_file_stamped(path)?.0)
}

/// [`read_file`], also returning the stamp of the file as read: its resolved path, the opened
/// handle's metadata and the hash of the bytes loaded. A file over the cap whose header names a
/// newer version is `OpenError::Load(LoadError::Newer)`.
pub fn read_file_stamped(path: &Path) -> Result<(Loaded, DiskStamp), OpenError> {
    // The open never blocks, so a FIFO swapped in after its stat is still refused.
    let (file, _) = crate::fsx::open_regular(path)?.ok_or(OpenError::NotAFile)?;
    let (bytes, meta) = read_bytes(file)?;
    let stamp = DiskStamp::new(std::fs::canonicalize(path)?, &meta, &bytes);
    Ok((load(&bytes)?, stamp))
}

/// Reads `file`, which must be a regular file of at most [`LIMITS`]`.hard_bytes`. Returns the
/// bytes and the handle's own metadata; nothing is loaded. The caller opens it, without blocking
/// (`O_NONBLOCK`) where the path may name a FIFO. Errors are `NotAFile`, `TooLarge`, `Io`, and
/// `Load(LoadError::Newer)` for a file over the cap whose header names a newer version.
pub fn read_bytes(file: File) -> Result<(Vec<u8>, Metadata), OpenError> {
    let max = u64::try_from(LIMITS.hard_bytes).unwrap_or(u64::MAX);
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(OpenError::NotAFile);
    }
    // The capped read below catches a file that grew past the limit after this check.
    if meta.len() > max {
        // Only the header is read, so a too-big newer board can still say it is newer.
        let mut prefix = Vec::with_capacity(SNIFF_BYTES);
        (&file)
            .take(u64::try_from(SNIFF_BYTES).unwrap_or(u64::MAX))
            .read_to_end(&mut prefix)?;
        return Err(too_large(&prefix));
    }
    Ok((read_capped(file, max)?, meta))
}

/// Whether Windows would open a device for `component`: the text before its first `.`, with
/// trailing spaces dropped, is CON, PRN, AUX, NUL, COM1 to COM9, LPT1 to LPT9, or COM or LPT
/// followed by a superscript 1, 2 or 3, in any ASCII case.
pub fn is_windows_reserved(component: &str) -> bool {
    let stem = component
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ');
    // Every device name starts with a three-letter ASCII word; a port takes exactly one digit or
    // superscript after it. A stem whose byte 3 is not a character boundary matches no word.
    let Some((prefix, rest)) = stem.split_at_checked(3) else {
        return false;
    };
    let prefix = prefix.to_ascii_uppercase();
    match prefix.as_str() {
        "CON" | "PRN" | "AUX" | "NUL" => rest.is_empty(),
        "COM" | "LPT" => matches!(
            rest,
            "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
        ),
        _ => false,
    }
}

/// Reads all of `r`, refusing it through [`too_large`] once more than `max` bytes come back.
fn read_capped(r: impl Read, max: u64) -> Result<Vec<u8>, OpenError> {
    let mut bytes = Vec::new();
    r.take(max.saturating_add(1)).read_to_end(&mut bytes)?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > max {
        return Err(too_large(&bytes));
    }
    Ok(bytes)
}

/// The error for a board over the cap: [`LoadError::Newer`] when `prefix` holds a header naming
/// a newer version, else [`OpenError::TooLarge`].
fn too_large(prefix: &[u8]) -> OpenError {
    match newer_than_build(prefix) {
        Some(found) => OpenError::Load(LoadError::Newer { found }),
        None => OpenError::TooLarge,
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Read as _};

    use super::{OpenError, read_capped};
    use crate::board::{LoadError, VERSION};

    #[test]
    fn one_byte_over_the_cap_is_too_large() {
        let got = read_capped(std::io::repeat(b'x').take(9), 8);
        assert!(matches!(got, Err(OpenError::TooLarge)), "{got:?}");
    }

    #[test]
    fn exactly_the_cap_is_read() {
        let got = read_capped(std::io::repeat(b'x').take(8), 8).unwrap();
        assert_eq!(got.len(), 8, "bytes read");
    }

    #[test]
    fn a_short_read_is_read() {
        let got = read_capped(Cursor::new(b"abc"), 8).unwrap();
        assert_eq!(got, b"abc", "bytes read");
    }

    #[test]
    fn a_capped_read_past_the_cap_with_a_newer_header_is_newer() {
        let mut bytes = format!("placemat-board version={}\n", VERSION + 1).into_bytes();
        bytes.resize(41, b'\n');
        let got = read_capped(Cursor::new(bytes), 40);
        assert!(
            matches!(&got, Err(OpenError::Load(LoadError::Newer { found })) if *found == VERSION + 1),
            "{got:?}"
        );
    }
}
