//! Opening a board file into a scene, the work the background executor does before the UI sees it.

use std::path::PathBuf;
use std::sync::Arc;

use placemat_core::board::{DiskStamp, Loaded, OpenError, read_file_stamped};
use placemat_core::scene::{Scene, TextMeasure};

/// A board read from disk with its scene built, ready to hand to the UI thread.
#[derive(Debug)]
#[non_exhaustive]
pub struct OpenedBoard {
    /// The path the board was read from; None for a board that has no file yet.
    pub path: Option<PathBuf>,
    /// The file as it was read, None for a board that has no file yet.
    pub stamp: Option<DiskStamp>,
    /// The loaded board, its warnings and whether it may be saved.
    pub loaded: Loaded,
    /// The scene built from the board.
    pub scene: Scene,
}

impl OpenedBoard {
    /// A new, empty board with no file yet, its scene built with `m`.
    pub fn empty(m: &dyn TextMeasure) -> OpenedBoard {
        let loaded = Loaded::empty();
        let scene = Scene::build(&loaded.board, m);
        OpenedBoard {
            path: None,
            stamp: None,
            loaded,
            scene,
        }
    }
}

/// Reads, loads and builds the scene; runs on the background executor.
pub fn open_board(path: PathBuf, m: Arc<dyn TextMeasure>) -> Result<OpenedBoard, OpenError> {
    let (loaded, stamp) = read_file_stamped(&path)?;
    let scene = Scene::build(&loaded.board, m.as_ref());
    Ok(OpenedBoard {
        path: Some(path),
        stamp: Some(stamp),
        loaded,
        scene,
    })
}
