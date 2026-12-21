//! `read_board`: confine the path, open the file once beneath the root, name the bytes read by a revision, and
//! answer one page of the board's elements in paint order, optionally only those in a region.

use placemat_core::board::{self, Access, Loaded};
use placemat_core::font::BundledMeasure;
use placemat_core::scene::{Rect, Scene};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use crate::beneath::OpenRoot;
use crate::confine::confine_board;
use crate::error::ToolError;
use crate::fence::escape;
use crate::shape;

/// Elements a page holds when the caller names no limit, and the most it may ask for.
const DEFAULT_LIMIT: u32 = 200;
const MAX_LIMIT: u32 = 500;
/// The most bytes a page's element array, or a whole `list_boards` answer, takes as sent, after
/// escaping.
pub(crate) const PAGE_BYTES: usize = 65_536;

/// Which elements a `read_board` call answers: those touching `region` (all when `None`),
/// skipping `offset` of them, at most `limit` (clamped to `1..=500`, default 200).
pub(crate) struct Query {
    pub(crate) region: Option<Rect>,
    pub(crate) offset: u32,
    pub(crate) limit: Option<u32>,
}

/// Reads the board at `path` under `root` and answers its root-relative path, revision, access,
/// the whole board's bounds, how many elements `query` matches, and one page of them in paint
/// order with `next_offset` when more remain.
pub(crate) fn read_board(
    root: &OpenRoot<'_>,
    path: &str,
    query: &Query,
) -> Result<Value, ToolError> {
    let (rel, bytes, loaded) = open_board(root, path)?;
    let scene = Scene::outline(&loaded.board, &BundledMeasure);
    let board = &loaded.board;
    let matched: Vec<_> = match query.region {
        Some(view) => scene
            .visible(view)
            .filter_map(|v| board.get(v.id))
            .collect(),
        None => board.paint_order().collect(),
    };
    // Shape only the elements a page can reach, measuring each as it will be sent, so the cap
    // holds for the escaped text and the answer carries exactly what was counted.
    let limit = query.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT) as usize;
    let offset = query.offset as usize;
    let mut page = Vec::new();
    let mut sent = 2;
    for e in matched.iter().skip(offset).take(limit) {
        let value = shape::element(e, &scene);
        let size = escape(&value.to_string()).len() + usize::from(!page.is_empty());
        if !page.is_empty() && sent + size > PAGE_BYTES {
            break;
        }
        sent += size;
        page.push(value);
    }
    let end = offset.saturating_add(page.len());
    let mut body = json!({
        "path": rel,
        "revision": revision(&bytes),
        "read_only": matches!(loaded.access, Access::ReadOnly { .. }),
        "bounds": scene.bounds().map(shape::outward),
        "count": matched.len(),
        "elements": page,
    });
    if end < matched.len() {
        body["next_offset"] = json!(end);
    }
    Ok(body)
}

/// Confines `path` under `root`, reads the file once beneath it and loads it: the
/// root-relative path, the bytes read and the loaded board.
pub(crate) fn open_board(
    root: &OpenRoot<'_>,
    path: &str,
) -> Result<(String, Vec<u8>, Loaded), ToolError> {
    let rel = confine_board(root.path(), path)?;
    let (bytes, _) = board::read_bytes(root.file(&rel)?)?;
    let loaded = board::load(&bytes)?;
    Ok((rel, bytes, loaded))
}

/// The first 16 hex digits of the SHA-256 of `bytes`, as the core's disk stamp names them.
pub(crate) fn revision(bytes: &[u8]) -> String {
    hex::encode(&Sha256::digest(bytes)[..8])
}
