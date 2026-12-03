//! The pure half of painting a label line at its exact size: a line shaped at its smaller
//! raster size is laid out at the exact size by scaling its metrics and glyph positions, and
//! GPUI's own `LineLayout::paint` then draws the raster glyphs at those positions.

use gpui_kit::{DecorationRun, LineLayout, ShapedGlyph, ShapedRun, TextRun, point};
use placemat_core::scene::glyph_px;

/// `layout` shaped at its raster size, laid out at the exact size `px`: width, ascent,
/// descent and every glyph position scaled by `px / layout.font_size`; font size, runs'
/// fonts, glyph ids, indices, emoji flags and length kept.
pub fn scaled(layout: &LineLayout, px: f32) -> LineLayout {
    let raster = f32::from(layout.font_size);
    // A zero raster size has nothing to scale from; keep the layout as shaped.
    let s = if raster > 0.0 { px / raster } else { 1.0 };
    let runs = layout
        .runs
        .iter()
        .map(|run| ShapedRun {
            font_id: run.font_id,
            glyphs: run
                .glyphs
                .iter()
                .map(|g| ShapedGlyph {
                    position: point(g.position.x * s, g.position.y * s),
                    ..g.clone()
                })
                .collect(),
        })
        .collect();
    LineLayout {
        font_size: layout.font_size,
        width: layout.width * s,
        ascent: layout.ascent * s,
        descent: layout.descent * s,
        runs,
        len: layout.len,
    }
}

/// The decoration runs GPUI paints `runs` with: the same lengths, colours and backgrounds,
/// no underline or strikethrough.
pub fn decorations(runs: &[TextRun]) -> Vec<DecorationRun> {
    runs.iter()
        .map(|run| DecorationRun {
            len: u32::try_from(run.len).unwrap_or(u32::MAX),
            color: run.color,
            background_color: run.background_color,
            underline: None,
            strikethrough: None,
        })
        .collect()
}

/// The size `label_lines` shapes a label of exact size `px` at: `glyph_px` at the window's
/// scale factor, settled unless the canvas is moving.
pub fn raster_px(px: f32, scale_factor: f64, moving: bool) -> f32 {
    glyph_px(px, scale_factor as f32, !moving)
}
