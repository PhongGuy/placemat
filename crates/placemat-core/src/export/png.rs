//! The PNG renderer: the export's own SVG, held to its caps in one pass, then parsed by usvg
//! and rasterised by resvg in batches of whole elements onto one pixmap.

use std::io;

use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg;

use super::svg::{self, Framed, written};
use super::{ExportError, Options, PNG_PIXELS_MAX, PNG_SIDE_MAX, Stats};
use crate::board::Board;

/// The fewest element bytes in one batch: 0 renders each element on its own.
/// At 0 the batching cost stays within the 10% budget against one whole render.
pub(super) const BATCH_BYTES_MIN: usize = 0;

/// Renders `board` as described in [`super::render_png`], batches closed at `min_bytes`;
/// `stop` is asked as in [`pixmap`] and once more before encoding. The stats are those of the
/// SVG pass.
pub(super) fn render(
    board: &Board,
    scale: u8,
    options: &Options,
    cap: usize,
    nodes: usize,
    min_bytes: usize,
    stop: &dyn Fn() -> bool,
) -> Result<(Vec<u8>, Stats), ExportError> {
    let (pixmap, stats) = pixmap(board, scale, options, cap, nodes, min_bytes, stop)?;
    if stop() {
        return Err(ExportError::Cancelled);
    }
    let png = pixmap.encode_png().map_err(|_| ExportError::Render)?;
    Ok((png, stats))
}

/// The board's pixels: the whole SVG is first written into a sink only to hold it to `cap`
/// and `nodes`, then each batch of whole elements is parsed and drawn onto one pixmap in
/// paint order, so only one batch's tree is alive at a time. `stop` is asked once the caps
/// hold and before each batch; a yes gives `Cancelled` at once. The stats are the sink pass's.
pub(super) fn pixmap(
    board: &Board,
    scale: u8,
    options: &Options,
    cap: usize,
    nodes: usize,
    min_bytes: usize,
    stop: &dyn Fn() -> bool,
) -> Result<(Pixmap, Stats), ExportError> {
    let (framed, w, h) = sized(board, scale, options)?;
    let too_large = || ExportError::TooLarge {
        width: w,
        height: h,
    };
    let stats = match svg::write_framed(&framed, board, options, &mut io::sink(), cap, nodes) {
        Ok(stats) => stats,
        Err(ExportError::TooLarge { .. }) => return Err(too_large()),
        Err(e) => return Err(e),
    };
    if stop() {
        return Err(ExportError::Cancelled);
    }
    let mut pixmap = Pixmap::new(w, h).ok_or(ExportError::Render)?;
    let s = f32::from(scale.clamp(1, 2));
    svg::batches(&framed, board, options, min_bytes, &mut |doc: &[u8]| {
        if stop() {
            return Err(ExportError::Cancelled);
        }
        let tree = tree(doc)?;
        resvg::render(&tree, Transform::from_scale(s, s), &mut pixmap.as_mut());
        Ok(())
    })?;
    Ok((pixmap, stats))
}

/// The board's pixels from one parse of the whole SVG, the reference the batches must equal.
#[cfg(test)]
pub(super) fn single(board: &Board, scale: u8, options: &Options) -> Result<Pixmap, ExportError> {
    use super::{PNG_NODES_MAX, PNG_SVG_BYTES_MAX};
    let (framed, w, h) = sized(board, scale, options)?;
    let mut bytes = Vec::new();
    match svg::write_framed(
        &framed,
        board,
        options,
        &mut bytes,
        PNG_SVG_BYTES_MAX,
        PNG_NODES_MAX,
    ) {
        Ok(_) => {}
        Err(ExportError::TooLarge { .. }) => {
            return Err(ExportError::TooLarge {
                width: w,
                height: h,
            });
        }
        Err(e) => return Err(e),
    }
    drop(framed);
    let tree = tree(&bytes)?;
    drop(bytes);
    let mut pixmap = Pixmap::new(w, h).ok_or(ExportError::Render)?;
    let s = f32::from(scale.clamp(1, 2));
    resvg::render(&tree, Transform::from_scale(s, s), &mut pixmap.as_mut());
    Ok(pixmap)
}

/// The framed board and its pixel size at `scale` (clamped to 1..=2), `TooLarge` past a
/// pixel limit.
fn sized(board: &Board, scale: u8, options: &Options) -> Result<(Framed, u32, u32), ExportError> {
    let s = scale.clamp(1, 2);
    let framed = svg::frame(board, options)?;
    // The pixel size comes from the viewBox as written, so the image matches the SVG exactly.
    let side = |v: f64| (written(v) * f64::from(s)).ceil();
    let (w, h) = (side(framed.frame[2]), side(framed.frame[3]));
    let side_max = f64::from(PNG_SIDE_MAX);
    if w > side_max || h > side_max || w * h > PNG_PIXELS_MAX as f64 {
        return Err(ExportError::TooLarge {
            width: w as u32,
            height: h as u32,
        });
    }
    Ok((framed, w as u32, h as u32))
}

/// The export's own SVG parsed for rasterising, with every `<image>` left unresolved.
pub(super) fn tree(svg: &[u8]) -> Result<usvg::Tree, ExportError> {
    // The writer never emits an image, so refuse them all rather than let usvg's defaults read
    // a file or decode a data URL.
    let options = usvg::Options {
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..usvg::Options::default()
    };
    usvg::Tree::from_data(svg, &options).map_err(|_| ExportError::Render)
}
