//! Where pasted shapes land and the words a refused copy, cut, paste or duplicate shows.

use std::hash::{DefaultHasher, Hash, Hasher};

use placemat_core::board::{LoadError, WriteError};
use placemat_core::edit::EditError;
use placemat_core::edit::clip::PasteError;
use placemat_core::scene::{Camera, Rect};

use crate::viewer::editor::{NOT_ADDED, refusal};

/// The banner text when the clipboard text is not Placemat shapes.
pub const NOT_SHAPES: &str = "The clipboard holds no Placemat shapes";
/// The banner text for a copy, cut or paste on a board made by a newer Placemat.
pub const READ_ONLY: &str =
    "This board was made by a newer Placemat, so shapes cannot be copied or pasted here";
/// The banner text when the offset shapes would leave the board's coordinate range.
pub const TOO_FAR: &str = "Those shapes would land too far from the middle of the board";
/// The banner text when the copied shapes would pass the board size limit.
pub const TOO_LARGE: &str = "Those shapes are too large to copy";
/// The banner text when the pasted board is over the size or a load limit.
pub const TOO_LARGE_TO_PASTE: &str = "Those shapes are too large to paste";

/// The screen distance in logical pixels between one paste and the next.
const STEP_PX: f64 = 20.0;

/// Counts consecutive pastes of the same text: 1 for new text, one more for each repeat.
#[derive(Debug, Default)]
pub struct Pastes {
    /// The last text's hash and byte length, so a large clipboard is not held twice.
    last: Option<(u64, usize)>,
    count: u32,
}

impl Pastes {
    /// The number of this paste of `text`: one more than the last when the text repeats, else 1.
    pub fn next(&mut self, text: &str) -> u32 {
        // A hash collision only mis-numbers one paste's step, so no full comparison is kept.
        let mut h = DefaultHasher::new();
        text.hash(&mut h);
        let key = Some((h.finish(), text.len()));
        if self.last == key {
            self.count = self.count.saturating_add(1);
        } else {
            self.last = key;
            self.count = 1;
        }
        self.count
    }
}

/// 20 screen pixels in board units at `zoom`, at least 1.
pub fn step(zoom: f64) -> i32 {
    // A float-to-int cast saturates and maps NaN to 0, which the floor of 1 then catches.
    ((STEP_PX / zoom).round() as i32).max(1)
}

/// The offset for paste number `n`: n steps from the source, or the set centred in `view` when
/// that would leave none of it in view.
pub fn placement(bounds: Rect, n: u32, step: i32, view: Rect) -> (i32, i32) {
    let d = stepped(n, step);
    let f = f64::from(d);
    let landed = Rect::new(bounds.x0 + f, bounds.y0 + f, bounds.x1 + f, bounds.y1 + f);
    if landed.intersects(&view) {
        return (d, d);
    }
    // Move the set's centre onto the view's centre; casts saturate at the coordinate edges.
    let centre = |lo: f64, hi: f64| (lo + hi) / 2.0;
    let dx = centre(view.x0, view.x1) - centre(bounds.x0, bounds.x1);
    let dy = centre(view.y0, view.y1) - centre(bounds.y0, bounds.y1);
    (dx.round() as i32, dy.round() as i32)
}

/// The duplicate offset in board units: one step at the camera's zoom, or 20 before the first
/// frame has fitted a camera.
pub fn duplicate_step(view: Option<(Camera, (f64, f64))>) -> i32 {
    view.map_or(STEP_PX as i32, |(camera, _)| step(camera.zoom))
}

/// The offset for paste `n` given the camera and viewport size, or `(n * 20, n * 20)` before
/// the first frame has fitted a camera.
pub fn paste_offset(bounds: Rect, n: u32, view: Option<(Camera, (f64, f64))>) -> (i32, i32) {
    match view {
        Some((camera, viewport)) => placement(bounds, n, step(camera.zoom), camera.view(viewport)),
        None => {
            let d = stepped(n, STEP_PX as i32);
            (d, d)
        }
    }
}

/// `n * step`, saturated into `i32`.
fn stepped(n: u32, step: i32) -> i32 {
    let d = i64::from(n).saturating_mul(i64::from(step));
    i32::try_from(d).unwrap_or(if d < 0 { i32::MIN } else { i32::MAX })
}

/// The banner text for a refused copy or cut: `READ_ONLY`, `TOO_LARGE`, else "Could not add the shape".
pub fn copy_notice(err: &WriteError) -> &'static str {
    match err {
        WriteError::ReadOnly { .. } => READ_ONLY,
        WriteError::TooLarge { .. } => TOO_LARGE,
        WriteError::OverLimit { .. } | _ => NOT_ADDED,
    }
}

/// The banner text for a refused paste or duplicate.
pub fn paste_notice(err: &PasteError) -> String {
    match err {
        // A board the loader refuses for its size is still shapes, just too many of them.
        PasteError::NotABoard(LoadError::TooLarge | LoadError::OverLimit { .. }) => {
            TOO_LARGE_TO_PASTE.to_owned()
        }
        PasteError::NotABoard(_) | PasteError::Empty => NOT_SHAPES.to_owned(),
        PasteError::Newer { found } => format!(
            "Those shapes come from a newer Placemat (board version {found}), so they cannot be pasted"
        ),
        PasteError::Limit(r) => refusal(r).to_owned(),
        PasteError::Edit(EditError::OutOfRange { .. }) => TOO_FAR.to_owned(),
        PasteError::Write(e) => copy_notice(e).to_owned(),
        PasteError::Edit(_) | _ => NOT_ADDED.to_owned(),
    }
}
