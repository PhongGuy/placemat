//! `read_board`: confine the path, open the file once, and name the bytes read by a revision.

use std::path::Path;

use placemat_core::board;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use crate::confine::confine_board;
#[cfg(unix)]
use crate::confine::same_file;
use crate::error::ToolError;

/// Reads the board at `path` under `root` and answers its root-relative path and revision.
pub(crate) fn read_board(root: &Path, path: &str) -> Result<Value, ToolError> {
    let confined = confine_board(root, path)?;
    // The identity taken before the open must match the handle opened, so a file swapped in
    // between the check and the open is not read. Windows has no stable identity in std.
    #[cfg(unix)]
    let before = std::fs::metadata(&confined.abs).map_err(|_| ToolError::NotFound)?;
    let (bytes, opened) = board::read_bytes(&confined.abs)?;
    #[cfg(unix)]
    if !same_file(&before, &opened) {
        return Err(ToolError::NotFound);
    }
    #[cfg(not(unix))]
    let _ = opened;
    Ok(json!({ "path": confined.rel, "revision": revision(&bytes) }))
}

/// The first 16 hex digits of the SHA-256 of `bytes`, as the core's disk stamp names them.
fn revision(bytes: &[u8]) -> String {
    hex::encode(&Sha256::digest(bytes)[..8])
}
