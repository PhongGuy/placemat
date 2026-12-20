//! `read_board`: confine the path, open the file once, name the bytes read by a revision, and
//! answer the board's elements in paint order.

use std::path::Path;

use placemat_core::board::{self, Access};
use placemat_core::font::BundledMeasure;
use placemat_core::scene::Scene;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use crate::confine::confine_board;
#[cfg(unix)]
use crate::confine::same_file;
use crate::error::ToolError;
use crate::shape;

/// Reads the board at `path` under `root` and answers its root-relative path, revision, access,
/// bounds and every element in paint order.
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
    let loaded = board::load(&bytes)?;
    let scene = Scene::build(&loaded.board, &BundledMeasure);
    let elements: Vec<Value> = loaded
        .board
        .paint_order()
        .map(|e| shape::element(e, &scene))
        .collect();
    Ok(json!({
        "path": confined.rel,
        "revision": revision(&bytes),
        "read_only": matches!(loaded.access, Access::ReadOnly { .. }),
        "bounds": scene.bounds().map(shape::outward),
        "count": elements.len(),
        "elements": elements,
    }))
}

/// The first 16 hex digits of the SHA-256 of `bytes`, as the core's disk stamp names them.
fn revision(bytes: &[u8]) -> String {
    hex::encode(&Sha256::digest(bytes)[..8])
}
