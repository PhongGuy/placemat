//! Opening a board file into an outline scene and its topmost fills, the work the background
//! executor does before the UI sees it.

use std::path::PathBuf;
use std::sync::Arc;

use placemat_core::board::{Access, DiskStamp, Loaded, OpenError, read_file_stamped};
use placemat_core::recovery::Restored;
use placemat_core::scene::{Scene, TextMeasure};

use crate::recovery::{BY_HAND, moved_text, shown_name};
use crate::viewer::fills::{FillStore, PREBUILD_MAX_BYTES};

/// A board with its scene built, ready to hand to the UI thread.
#[derive(Debug)]
#[non_exhaustive]
pub struct OpenedBoard {
    /// The path of the board's file; None for a board that has no file yet.
    pub path: Option<PathBuf>,
    /// The file as it was last read, None for a board that has no file yet.
    pub stamp: Option<DiskStamp>,
    /// The loaded board, its warnings and whether it may be saved.
    pub loaded: Loaded,
    /// Whether the board holds work that no file of its own does, so that it opens unsaved.
    pub unsaved: bool,
    /// Whether the board is a recovery copy opened like any other file, which gets a new copy of
    /// its own as soon as it is shown. Never set for a read-only one.
    pub by_hand: bool,
    /// The raw name of the file that a recovery copy named but no longer vouches for. It comes from
    /// a file and is not to be trusted.
    pub name: Option<String>,
    /// Why a board from a recovery copy opens without a file, when that needs saying.
    pub note: Option<String>,
    /// The scene built from the board, without fill lines.
    pub scene: Scene,
    /// The topmost fills, built ahead of the first frame.
    pub(crate) fills: FillStore,
}

impl OpenedBoard {
    /// A new, empty board with no file yet, its outline scene built with `m`. Later edits keep
    /// the fill lines out of the scene, so it opens like any other.
    pub fn empty(m: &dyn TextMeasure) -> OpenedBoard {
        let loaded = Loaded::empty();
        let scene = Scene::outline(&loaded.board, m);
        OpenedBoard {
            path: None,
            stamp: None,
            loaded,
            unsaved: false,
            by_hand: false,
            name: None,
            note: None,
            scene,
            fills: FillStore::default(),
        }
    }

    /// The board given back from a recovery copy, unsaved, with its file if the copy still vouches
    /// for one, and a note if it names one it no longer vouches for. Builds the scene and topmost
    /// fills with `m`, so it is background work.
    pub fn restored(restored: Restored, m: &dyn TextMeasure) -> OpenedBoard {
        let Restored {
            loaded, name, file, ..
        } = restored;
        // Without a name no file was ever chosen, so there is nothing to explain.
        let lost = name.filter(|_| file.is_none());
        OpenedBoard {
            unsaved: true,
            note: lost
                .as_deref()
                .map(|name| moved_text(&shown_name(Some(name)))),
            name: lost,
            ..Self::built(file, loaded, m)
        }
    }

    /// The board of a recovery copy that was opened like any other file: without that file, since
    /// an offer could remove it later. Unsaved, with a note, unless it is read-only.
    pub fn detached(self) -> OpenedBoard {
        let unsaved = matches!(self.loaded.access, Access::ReadWrite);
        OpenedBoard {
            path: None,
            stamp: None,
            unsaved,
            by_hand: unsaved,
            note: unsaved.then(|| BY_HAND.to_owned()),
            ..self
        }
    }

    /// `loaded` as the board of `file`, with its outline scene and topmost fills built with `m`.
    fn built(
        file: Option<(PathBuf, DiskStamp)>,
        loaded: Loaded,
        m: &dyn TextMeasure,
    ) -> OpenedBoard {
        let (path, stamp) = file.unzip();
        let scene = Scene::outline(&loaded.board, m);
        let fills = FillStore::prebuilt(&scene, PREBUILD_MAX_BYTES);
        OpenedBoard {
            path,
            stamp,
            loaded,
            unsaved: false,
            by_hand: false,
            name: None,
            note: None,
            scene,
            fills,
        }
    }
}

/// Reads and loads the board, then builds its outline scene and topmost fills; runs on the
/// background executor.
pub fn open_board(path: PathBuf, m: Arc<dyn TextMeasure>) -> Result<OpenedBoard, OpenError> {
    let (loaded, stamp) = read_file_stamped(&path)?;
    Ok(OpenedBoard::built(Some((path, stamp)), loaded, m.as_ref()))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use placemat_core::scene::{FixedAdvance, SetKind};

    use super::*;

    const MEASURE: FixedAdvance = FixedAdvance::new(0.6, 1.25);

    #[test]
    fn an_opened_board_has_an_outline_scene_and_its_fills_ready() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../placemat-core/tests/fixtures/boards/perf/grid-1000.board");
        let opened = open_board(path, Arc::new(MEASURE)).unwrap();
        let mut fills = 0;
        for v in opened.scene.visible(opened.scene.bounds().unwrap()) {
            let lines = v.geometry.rough.iter().any(|s| s.kind == SetKind::Sketch);
            assert!(!lines, "{}: the scene holds fill lines", v.id);
            if let Some(key) = v.fill {
                assert!(opened.fills.holds(&key), "{}: not built", v.id);
                fills += 1;
            }
        }
        assert_eq!(fills, 201);
    }

    #[test]
    fn a_new_boards_scene_leaves_out_the_fills_of_what_is_drawn_on_it() {
        let hatched = "placemat-board version=1\n\nrect \"b\" {\n    at 0 0\n    seed 1\n    \
                       size 200 100\n    fill \"#a5d8ff\" style=hachure\n    \
                       stroke \"#1e1e1e\" width=2 roughness=1 dash=solid\n    z \"a1\"\n}\n";
        let board = placemat_core::board::load(hatched.as_bytes())
            .unwrap()
            .board;
        let id = board.elements().next().unwrap().id.clone();
        let mut opened = OpenedBoard::empty(&MEASURE);
        opened.scene.invalidate(&board, &MEASURE, &id);
        let all = opened.scene.bounds().unwrap();
        let drawn = opened.scene.visible(all).next().unwrap();
        assert!(drawn.fill.is_some());
        assert_eq!(drawn.geometry.rough.len(), 1, "the outline alone");
    }
}
