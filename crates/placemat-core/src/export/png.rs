//! The PNG renderer: the export's own SVG, held to its caps, parsed by usvg and rasterised by
//! resvg in batches of whole elements onto one pixmap. Fill lines are built only while an
//! element is written.

use std::io;

use ::png::{BitDepth, ColorType, DeflateCompression, EncodingError, Filter};
use resvg::tiny_skia::{Color, Pixmap, Transform};
use resvg::usvg;

use super::svg::{self, Build, Framed, Limits, written};
use super::{Cap, ExportError, Options, PNG_PIXELS_MAX, PNG_SIDE_MAX, Shown, Stats, View};
use crate::board::{Board, Colour};
use crate::scene::{Rect, Scene};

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
    let png = encode(&pixmap)?;
    Ok((png, stats))
}

/// `pixmap` as an 8-bit PNG of its demultiplied pixels: RGB when every pixel is opaque, else
/// RGBA. An encoder error is `ExportError::Render`.
pub(super) fn encode(pixmap: &Pixmap) -> Result<Vec<u8>, ExportError> {
    // An opaque pixel is stored as its plain colour, so only the alpha bytes have to go.
    let (colour, data) = if pixmap.pixels().iter().all(|p| p.is_opaque()) {
        let mut rgb = Vec::with_capacity(pixmap.pixels().len() * 3);
        for p in pixmap.pixels() {
            rgb.extend_from_slice(&[p.red(), p.green(), p.blue()]);
        }
        (ColorType::Rgb, rgb)
    } else {
        (ColorType::Rgba, pixmap.clone().take_demultiplied())
    };
    written_as(pixmap, colour, &data).map_err(|_| ExportError::Render)
}

/// `data`, the pixels of `pixmap` laid out as `colour`, written as a whole PNG.
fn written_as(pixmap: &Pixmap, colour: ColorType, data: &[u8]) -> Result<Vec<u8>, EncodingError> {
    let mut out = Vec::new();
    let mut encoder = ::png::Encoder::new(&mut out, pixmap.width(), pixmap.height());
    encoder.set_color(colour);
    encoder.set_depth(BitDepth::Eight);
    // Row filters and harder compression cost seconds on a large drawing; dense ink pays in size.
    encoder.set_filter(Filter::NoFilter);
    encoder.set_deflate_compression(DeflateCompression::Level(3));
    let mut writer = encoder.write_header()?;
    writer.write_image_data(data)?;
    writer.finish()?;
    Ok(out)
}

/// The board's pixels: the whole SVG is first written into a sink only to hold it to `cap`
/// and `nodes`, then each batch of whole elements is parsed and drawn onto one pixmap in
/// paint order, so only one batch's tree is alive at a time. `stop` is asked once the caps
/// hold and before each element; a yes gives `Cancelled` at once. The stats are the sink pass's.
pub(super) fn pixmap(
    board: &Board,
    scale: u8,
    options: &Options,
    cap: usize,
    nodes: usize,
    min_bytes: usize,
    stop: &dyn Fn() -> bool,
) -> Result<(Pixmap, Stats), ExportError> {
    let (framed, width, height) = sized(svg::frame(board, options)?, scale)?;
    let canvas = Canvas {
        width,
        height,
        scale: f32::from(scale.clamp(1, 2)),
        fill: None,
    };
    let limits = Limits {
        cap,
        nodes,
        min_bytes,
    };
    paint(&framed, board, options, &canvas, &limits, stop)
}

/// The view's pixels, culled on the outline scene and drawn element by element as
/// [`svg::drafted`] describes onto a pixmap filled with the background, with what they show.
/// The pixel caps are decided before `stop` is first asked; the detail caps while drawing.
pub(super) fn view_pixmap(
    board: &Board,
    view: &View,
    options: &Options,
    cap: usize,
    nodes: usize,
    min_bytes: usize,
    stop: &dyn Fn() -> bool,
) -> Result<(Pixmap, Shown), ExportError> {
    let (framed, canvas, shown) = fitted(board, view, options, Scene::outline)?;
    let limits = Limits {
        cap,
        nodes,
        min_bytes,
    };
    let mut pixmap = blank(&canvas)?;
    let s = canvas.scale;
    let drawn = svg::drafted(
        &framed,
        board,
        &bare(options),
        &limits,
        stop,
        &mut |doc: &[u8]| {
            let tree = tree(doc)?;
            resvg::render(&tree, Transform::from_scale(s, s), &mut pixmap.as_mut());
            Ok(())
        },
    );
    match drawn {
        Ok(()) => Ok((pixmap, shown)),
        Err(ExportError::TooLarge { .. }) => Err(canvas.too_large()),
        Err(e) => Err(e),
    }
}

/// The view encoded as a PNG of at most `view.bytes_max` bytes, `TooLarge` past it. `stop` is
/// asked as in [`view_pixmap`] and before each encoding: once per element it meets plus two in
/// all, or plus three when the first PNG is over the limit.
pub(super) fn view(
    board: &Board,
    view: &View,
    options: &Options,
    cap: usize,
    nodes: usize,
    min_bytes: usize,
    stop: &dyn Fn() -> bool,
) -> Result<(Vec<u8>, Shown), ExportError> {
    let (pixmap, shown) = view_pixmap(board, view, options, cap, nodes, min_bytes, stop)?;
    if stop() {
        return Err(ExportError::Cancelled);
    }
    let png = encode(&pixmap)?;
    let over = |png: &[u8]| view.bytes_max.is_some_and(|max| png.len() > max);
    if !over(&png) {
        return Ok((png, shown));
    }
    // Row filters pack smooth shades such as faint ink tighter, so try them before refusing.
    drop(png);
    if stop() {
        return Err(ExportError::Cancelled);
    }
    let png = pixmap.encode_png().map_err(|_| ExportError::Render)?;
    if over(&png) {
        return Err(ExportError::TooLarge {
            width: shown.width,
            height: shown.height,
            cap: Cap::Bytes,
        });
    }
    Ok((png, shown))
}

/// The view's pixels from one parse of its whole SVG, the reference its batches must equal.
#[cfg(test)]
pub(super) fn view_single(
    board: &Board,
    view: &View,
    options: &Options,
) -> Result<Pixmap, ExportError> {
    let (framed, canvas, _) = fitted(board, view, options, Scene::build)?;
    one_render(&framed, board, &bare(options), &canvas)
}

/// The size of a pixmap, the scale it is drawn at and the colour it is filled with first.
struct Canvas {
    width: u32,
    height: u32,
    scale: f32,
    fill: Option<Colour>,
}

impl Canvas {
    /// The detail refusal for an image of this size.
    fn too_large(&self) -> ExportError {
        ExportError::TooLarge {
            width: self.width,
            height: self.height,
            cap: Cap::Detail,
        }
    }
}

/// The cap pass, then the batches drawn onto a fresh canvas, as [`pixmap`] describes.
fn paint(
    framed: &Framed,
    board: &Board,
    options: &Options,
    canvas: &Canvas,
    limits: &Limits,
    stop: &dyn Fn() -> bool,
) -> Result<(Pixmap, Stats), ExportError> {
    let stats = match svg::write_framed(
        framed,
        board,
        options,
        &mut io::sink(),
        limits.cap,
        limits.nodes,
    ) {
        Ok(stats) => stats,
        Err(ExportError::TooLarge { .. }) => return Err(canvas.too_large()),
        Err(e) => return Err(e),
    };
    let mut pixmap = blank(canvas)?;
    let s = canvas.scale;
    // The pass above held the whole SVG to the caps, so the drawing counts against none.
    let limits = Limits {
        cap: usize::MAX,
        nodes: usize::MAX,
        ..*limits
    };
    svg::drafted(
        framed,
        board,
        options,
        &limits,
        stop,
        &mut |doc: &[u8]| {
            let tree = tree(doc)?;
            resvg::render(&tree, Transform::from_scale(s, s), &mut pixmap.as_mut());
            Ok(())
        },
    )?;
    Ok((pixmap, stats))
}

/// A pixmap of the canvas's size, filled with its colour when it has one.
fn blank(canvas: &Canvas) -> Result<Pixmap, ExportError> {
    let mut pixmap = Pixmap::new(canvas.width, canvas.height).ok_or(ExportError::Render)?;
    if let Some(colour) = canvas.fill {
        let [r, g, b, a] = colour.channels();
        pixmap.fill(Color::from_rgba8(r, g, b, a));
    }
    Ok(pixmap)
}

/// `options` without a background: a view fills its pixmap instead, since at the edge of the
/// range an f32 rect loses its height.
fn bare(options: &Options) -> Options {
    Options {
        background: None,
        ..*options
    }
}

/// The view framed and fitted: a scale of at most 2 that brings the longest written side to
/// `max_side`, each pixel side clamped to `1..=max_side`, then held to the pixel limits.
fn fitted(
    board: &Board,
    view: &View,
    options: &Options,
    build: Build,
) -> Result<(Framed, Canvas, Shown), ExportError> {
    let framed = svg::frame_built(board, options, view.region, build)?;
    let [x, y, w, h] = framed.frame.map(written);
    let side_max = view.max_side.max(1);
    let scale = (f64::from(side_max) / w.max(h)).min(2.0);
    // The clamp keeps float error from making a side 0 or one past `max_side`.
    let side = |v: f64| ((v * scale).ceil() as u32).clamp(1, side_max);
    let (width, height) = (side(w), side(h));
    if width > PNG_SIDE_MAX
        || height > PNG_SIDE_MAX
        || u64::from(width) * u64::from(height) > PNG_PIXELS_MAX
    {
        return Err(ExportError::TooLarge {
            width,
            height,
            cap: Cap::Pixels,
        });
    }
    let shown = Shown {
        scale,
        region: Rect::new(x, y, x + w, y + h),
        width,
        height,
        drawn: svg::drawn(&framed),
    };
    let canvas = Canvas {
        width,
        height,
        scale: scale as f32,
        fill: options.background,
    };
    Ok((framed, canvas, shown))
}

/// The board's pixels from one parse of the whole SVG, the reference the batches must equal.
#[cfg(test)]
pub(super) fn single(board: &Board, scale: u8, options: &Options) -> Result<Pixmap, ExportError> {
    let (framed, width, height) = sized(svg::frame_view(board, options, None)?, scale)?;
    let canvas = Canvas {
        width,
        height,
        scale: f32::from(scale.clamp(1, 2)),
        fill: None,
    };
    one_render(&framed, board, options, &canvas)
}

/// One parse and one render of the framed SVG onto a fresh canvas, under the PNG caps.
#[cfg(test)]
fn one_render(
    framed: &Framed,
    board: &Board,
    options: &Options,
    canvas: &Canvas,
) -> Result<Pixmap, ExportError> {
    use super::{PNG_NODES_MAX, PNG_SVG_BYTES_MAX};
    let mut bytes = Vec::new();
    match svg::write_framed(
        framed,
        board,
        options,
        &mut bytes,
        PNG_SVG_BYTES_MAX,
        PNG_NODES_MAX,
    ) {
        Ok(_) => {}
        Err(ExportError::TooLarge { .. }) => return Err(canvas.too_large()),
        Err(e) => return Err(e),
    }
    let tree = tree(&bytes)?;
    drop(bytes);
    let mut pixmap = blank(canvas)?;
    let s = canvas.scale;
    resvg::render(&tree, Transform::from_scale(s, s), &mut pixmap.as_mut());
    Ok(pixmap)
}

/// `framed` with its pixel size at `scale` (clamped to 1..=2), `TooLarge` past a pixel limit.
fn sized(framed: Framed, scale: u8) -> Result<(Framed, u32, u32), ExportError> {
    let s = scale.clamp(1, 2);
    // The pixel size comes from the viewBox as written, so the image matches the SVG exactly.
    let side = |v: f64| (written(v) * f64::from(s)).ceil();
    let (w, h) = (side(framed.frame[2]), side(framed.frame[3]));
    let side_max = f64::from(PNG_SIDE_MAX);
    if w > side_max || h > side_max || w * h > PNG_PIXELS_MAX as f64 {
        return Err(ExportError::TooLarge {
            width: w as u32,
            height: h as u32,
            cap: Cap::Pixels,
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
