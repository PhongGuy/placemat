//! Scaling a shaped line from its raster size to its exact size.

use gpui_kit::{
    FontId, GlyphId, Hsla, LineLayout, ShapedGlyph, ShapedRun, TextRun, font, point, px,
};
use placemat_app::viewer::glyphs::{decorations, scaled};

/// A line shaped at 80 px: two glyphs in one font, an emoji raised 4 px in another.
fn layout() -> LineLayout {
    let glyph = |id, x: f32, y: f32, index, is_emoji| ShapedGlyph {
        id: GlyphId(id),
        position: point(px(x), px(y)),
        index,
        is_emoji,
    };
    LineLayout {
        font_size: px(80.0),
        width: px(100.0),
        ascent: px(60.0),
        descent: px(20.0),
        runs: vec![
            ShapedRun {
                font_id: FontId(3),
                glyphs: vec![glyph(1, 0.0, 0.0, 0, false), glyph(2, 40.0, 0.0, 1, false)],
            },
            ShapedRun {
                font_id: FontId(4),
                glyphs: vec![glyph(9, 70.0, -4.0, 2, true)],
            },
        ],
        len: 6,
    }
}

#[test]
fn scaling_stretches_width_metrics_and_positions_to_the_exact_size() {
    let s = scaled(&layout(), 100.0);
    assert_eq!(s.font_size, px(80.0), "the raster size stays");
    assert_eq!(
        (s.width, s.ascent, s.descent),
        (px(125.0), px(75.0), px(25.0))
    );
    let at: Vec<_> = s
        .runs
        .iter()
        .flat_map(|r| &r.glyphs)
        .map(|g| g.position)
        .collect();
    assert_eq!(
        at,
        [
            point(px(0.0), px(0.0)),
            point(px(50.0), px(0.0)),
            point(px(87.5), px(-5.0))
        ]
    );
}

#[test]
fn scaling_keeps_ids_indices_fonts_and_emoji() {
    let s = scaled(&layout(), 100.0);
    assert_eq!(s.len, 6);
    let fonts: Vec<_> = s.runs.iter().map(|r| r.font_id).collect();
    assert_eq!(fonts, [FontId(3), FontId(4)]);
    let glyphs: Vec<_> = s
        .runs
        .iter()
        .flat_map(|r| &r.glyphs)
        .map(|g| (g.id, g.index, g.is_emoji))
        .collect();
    assert_eq!(
        glyphs,
        [
            (GlyphId(1), 0, false),
            (GlyphId(2), 1, false),
            (GlyphId(9), 2, true)
        ]
    );
}

#[test]
fn scaling_to_the_raster_size_changes_nothing() {
    let (l, s) = (layout(), scaled(&layout(), 80.0));
    assert_eq!(
        (s.width, s.ascent, s.descent),
        (l.width, l.ascent, l.descent)
    );
    let pos = |x: &LineLayout| -> Vec<_> {
        x.runs
            .iter()
            .flat_map(|r| &r.glyphs)
            .map(|g| g.position)
            .collect()
    };
    assert_eq!(pos(&s), pos(&l));
}

#[test]
fn decorations_carry_each_runs_colours_and_length() {
    let ink = Hsla {
        h: 0.0,
        s: 0.0,
        l: 0.1,
        a: 1.0,
    };
    let (fg, bg) = (
        Hsla {
            h: 0.6,
            s: 0.1,
            l: 0.5,
            a: 1.0,
        },
        Hsla {
            h: 0.6,
            s: 0.1,
            l: 0.9,
            a: 1.0,
        },
    );
    let run = |len, color, background_color| TextRun {
        len,
        font: font("Inter"),
        color,
        background_color,
        underline: None,
        strikethrough: None,
    };
    let d = decorations(&[run(2, ink, None), run(8, fg, Some(bg)), run(0, ink, None)]);
    let got: Vec<_> = d
        .iter()
        .map(|r| {
            (
                r.len,
                r.color,
                r.background_color,
                r.underline.is_none(),
                r.strikethrough.is_none(),
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            (2, ink, None, true, true),
            (8, fg, Some(bg), true, true),
            (0, ink, None, true, true)
        ]
    );
}
