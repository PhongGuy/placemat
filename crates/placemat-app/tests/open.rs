//! Opening a board file into a built scene, and the failures that leave the app as it was.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use placemat_app::viewer::open::{OpenedBoard, open_board};
use placemat_core::board::OpenError;
use placemat_core::font::advance_sum;
use placemat_core::scene::{FixedAdvance, Rect};

const STUB: FixedAdvance = FixedAdvance::new(0.5, 1.25);

fn fixture(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../placemat-core/tests/fixtures/boards")
        .join(rel)
}

#[test]
fn a_board_file_opens_with_its_scene_built() {
    let path = fixture("perf/grid-1000.board");
    let opened = open_board(path.clone(), Arc::new(STUB)).unwrap();
    assert_eq!(opened.path.as_deref(), Some(path.as_path()));
    assert!(opened.stamp.is_some());
    assert_eq!(opened.loaded.board.len(), 1000);
    let everything = Rect::new(-1e12, -1e12, 1e12, 1e12);
    assert_eq!(opened.scene.visible(everything).count(), 1000);
}

#[test]
fn a_missing_path_is_an_io_error() {
    let r = open_board(fixture("no-such.board"), Arc::new(STUB));
    assert!(matches!(r, Err(OpenError::Io(_))), "{:?}", r.err());
}

#[test]
fn a_directory_is_not_a_file() {
    let r = open_board(fixture("canonical"), Arc::new(STUB));
    assert!(matches!(r, Err(OpenError::NotAFile)), "{:?}", r.err());
}

#[test]
fn text_that_is_not_a_board_is_a_load_error() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("broken.board");
    std::fs::write(&path, "not a board").unwrap();
    let r = open_board(path, Arc::new(STUB));
    assert!(matches!(r, Err(OpenError::Load(_))), "{:?}", r.err());
}

#[test]
fn a_char_with_no_advance_counts_one_em() {
    let advance = |c: char| (c != '?').then_some(3.0);
    assert_eq!(advance_sum("a?b", 10.0, advance), 3.0 + 10.0 + 3.0);
}

#[test]
fn an_opened_board_crosses_threads() {
    fn send<T: Send>() {}
    send::<OpenedBoard>();
}
