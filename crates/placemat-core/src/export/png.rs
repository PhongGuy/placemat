//! The PNG renderer: the export's own SVG, parsed by usvg and rasterised by resvg, in an order
//! that keeps only one large buffer alive at a time.

use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg;

use super::svg::{self, written};
use super::{ExportError, Options, PNG_PIXELS_MAX, PNG_SIDE_MAX};
use crate::board::Board;

/// Renders `board` as described in [`super::render_png`].
pub(super) fn render(
    board: &Board,
    scale: u8,
    options: &Options,
    cap: usize,
    nodes: usize,
) -> Result<Vec<u8>, ExportError> {
    let s = scale.clamp(1, 2);
    let framed = svg::frame(board, options)?;
    // The pixel size comes from the viewBox as written, so the image matches the SVG exactly.
    let side = |v: f64| (written(v) * f64::from(s)).ceil();
    let (w, h) = (side(framed.frame[2]), side(framed.frame[3]));
    let too_large = || ExportError::TooLarge {
        width: w as u32,
        height: h as u32,
    };
    let side_max = f64::from(PNG_SIDE_MAX);
    if w > side_max || h > side_max || w * h > PNG_PIXELS_MAX as f64 {
        return Err(too_large());
    }
    let mut bytes = Vec::new();
    match svg::write_framed(&framed, board, options, &mut bytes, cap, nodes) {
        Ok(_) => {}
        Err(ExportError::TooLarge { .. }) => return Err(too_large()),
        Err(e) => return Err(e),
    }
    drop(framed);
    let tree = tree(&bytes)?;
    drop(bytes);
    let mut pixmap = Pixmap::new(w as u32, h as u32).ok_or(ExportError::Render)?;
    let s = f32::from(s);
    resvg::render(&tree, Transform::from_scale(s, s), &mut pixmap.as_mut());
    drop(tree);
    pixmap.encode_png().map_err(|_| ExportError::Render)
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
