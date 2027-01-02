//! Scaling a shaped line from its raster size to its exact size, and the frame that makes a row
//! read in its paragraph's direction.

use std::sync::Arc;

use gpui_kit::{
    FontId, GlyphId, Hsla, LineLayout, ShapedGlyph, ShapedRun, TextRun, font, point, px,
};
use placemat_app::viewer::glyphs::{Frame, decorations, frames, raster_px, scaled, shape_row};
use placemat_core::scene::{LabelLine, glyph_px, label_px};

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
                glyphs: [glyph(1, 0.0, 0.0, 0, false), glyph(2, 40.0, 0.0, 1, false)]
                    .into_iter()
                    .collect(),
            },
            ShapedRun {
                font_id: FontId(4),
                glyphs: [glyph(9, 70.0, -4.0, 2, true)].into_iter().collect(),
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

#[test]
fn the_raster_size_is_glyph_px_settled_unless_moving() {
    for scale in [1.0_f64, 2.0] {
        for px in [4.0_f32, 30.5, 59.7, 87.48, 200.0] {
            let sf = scale as f32;
            assert_eq!(
                raster_px(px, scale, true),
                glyph_px(px, sf, false),
                "{px} moving at {scale}"
            );
            assert_eq!(
                raster_px(px, scale, false),
                glyph_px(px, sf, true),
                "{px} settled at {scale}"
            );
        }
    }
    assert_ne!(
        raster_px(30.5, 1.0, true),
        raster_px(30.5, 1.0, false),
        "the regimes differ at 30.5 px"
    );
}

/// The raster sizes one family reaches over a session at `scale`: the hand fixture's three
/// world sizes, zoomed from fit to 8x and back in 1.1x wheel notches and in 1.01x trackpad
/// steps, resting (settled) after every fourth step.
fn session_sizes(scale: f64) -> std::collections::BTreeSet<u32> {
    let fit = 2.18692_f64;
    let mut sizes = std::collections::BTreeSet::new();
    for step in [1.1_f64, 1.01] {
        let n = (8.0_f64.ln() / step.ln()).ceil() as i32;
        let path = (0..=n).chain((0..n).rev());
        for (i, k) in path.enumerate() {
            let zoom = fit * step.powi(k);
            let moving = i % 4 != 3;
            for world in [40.0_f32, 20.0, 200.0] {
                if let Some(px) = label_px(world, zoom) {
                    sizes.insert(raster_px(px, scale, moving).to_bits());
                }
            }
        }
    }
    sizes
}

#[test]
fn a_zoom_session_rasters_a_bounded_set_of_sizes() {
    for scale in [1.0_f64, 2.0] {
        let distinct = session_sizes(scale).len();
        let bound = 49 + 64 * scale as usize;
        println!("raster sizes per family at scale {scale}: {distinct} (bound {bound})");
        assert!(
            distinct <= bound,
            "{distinct} raster sizes at scale {scale}, over {bound}"
        );
    }
}

/// The frames of a label of `rows`, each with whether it continues the one before it.
fn framed(rows: &[(&str, bool)]) -> Vec<Option<Frame>> {
    let line = |&(text, continues): &(&str, bool)| {
        let mut line = LabelLine::new(text);
        line.continues = continues;
        line
    };
    frames(&rows.iter().map(line).collect::<Vec<_>>())
}

const RTL: Option<Frame> = Some(Frame::RightToLeft);
const LTR: Option<Frame> = Some(Frame::LeftToRight);

#[test]
fn every_row_of_a_right_to_left_paragraph_is_framed() {
    let rows = [
        ("שלום", false),
        ("paypal שולח", true),
        ("123.", true),
        ("to…", true),
    ];
    assert_eq!(framed(&rows), [RTL; 4]);
    // The first strong letter decides, though digits or punctuation stand before it.
    assert_eq!(framed(&[("(12)", false), ("مرحبا", true)]), [RTL; 2]);
}

#[test]
fn a_left_to_right_paragraph_frames_only_a_row_that_would_turn() {
    let rows = [
        ("Send", false),
        ("הודעה to", true),
        ("12 paypal", true),
        ("34", true),
    ];
    assert_eq!(framed(&rows), [None, LTR, None, None]);
}

#[test]
fn a_paragraph_without_a_letter_is_not_framed() {
    assert_eq!(framed(&[("12 +", false), ("34.", true)]), [None; 2]);
}

#[test]
fn each_source_line_has_its_own_direction() {
    let rows = [
        ("שלום", false),
        ("", false),
        ("paypal", false),
        ("34", false),
    ];
    assert_eq!(framed(&rows), [RTL, None, None, None]);
}

#[test]
fn a_direction_mark_that_opens_a_paragraph_decides_it() {
    for mark in ['\u{200F}', '\u{061C}'] {
        let first = format!("{mark}paypal");
        assert_eq!(framed(&[(&first, false), ("sends", true)]), [RTL; 2]);
    }
    let first = "\u{200E}שלום";
    assert_eq!(framed(&[(first, false), ("עולם", true)]), [None, LTR]);
}

#[test]
fn a_row_with_a_tag_is_never_framed() {
    let rows = [("שלום", false), ("a\u{202E}b", true), ("paypal", true)];
    assert_eq!(framed(&rows), [RTL, None, RTL]);
}

#[test]
fn a_tags_own_letters_do_not_decide_a_direction() {
    for hidden in ['\u{202B}', '\u{2066}'] {
        let hebrew = format!("{hidden}שלום עולם");
        let rows = [
            (hebrew.as_str(), false),
            ("שלום to", true),
            ("paypal", true),
        ];
        assert_eq!(framed(&rows), [None, RTL, RTL], "{hidden:?} before Hebrew");
        let english = format!("{hidden}Send");
        let rows = [
            (english.as_str(), false),
            ("שלום to", true),
            ("paypal", true),
        ];
        assert_eq!(
            framed(&rows),
            [None, LTR, None],
            "{hidden:?} before English"
        );
        let alone = hidden.to_string();
        let rows = [(alone.as_str(), false), ("שלום", true), ("paypal", true)];
        assert_eq!(framed(&rows), [None, RTL, RTL], "{hidden:?} alone");
        // Between tags and after one, the text still counts.
        let between = format!("{hidden}12 {hidden}שלום{hidden}a");
        let rows = [(between.as_str(), false), ("paypal", true)];
        assert_eq!(framed(&rows), [None, RTL], "{hidden:?} around Hebrew");
    }
}

#[test]
fn a_framed_row_comes_back_without_its_marks() {
    let run = |len| TextRun {
        len,
        font: font("Inter"),
        ..TextRun::default()
    };
    let glyph = |id, x: f32, index| ShapedGlyph {
        id: GlyphId(id),
        position: point(px(x), px(0.0)),
        index,
        is_emoji: false,
    };
    // Every mark has a glyph, and the closing one a font of its own.
    let raw = Arc::new(LineLayout {
        font_size: px(10.0),
        width: px(20.0),
        runs: vec![
            ShapedRun {
                font_id: FontId(1),
                glyphs: [glyph(7, 0.0, 0), glyph(8, 0.0, 5), glyph(9, 10.0, 3)]
                    .into_iter()
                    .collect(),
            },
            ShapedRun {
                font_id: FontId(2),
                glyphs: [glyph(7, 20.0, 7)].into_iter().collect(),
            },
        ],
        len: 10,
        ..LineLayout::default()
    });
    for (frame, mark) in [(LTR, '\u{202A}'), (RTL, '\u{202B}')] {
        let line = LabelLine::new("אב");
        let laid = shape_row(&line, frame, &[run(2), run(2)], 20.0, |text, runs| {
            assert_eq!(text.as_ref(), format!("{mark}אב\u{202C}"));
            assert_eq!(runs, [run(5), run(5)], "the outer runs take the marks in");
            Arc::clone(&raw)
        });
        assert_eq!((laid.len, laid.width), (4, px(40.0)));
        let [only] = laid.runs.as_slice() else {
            panic!("a run of marks alone stays: {laid:?}");
        };
        assert_eq!(only.font_id, FontId(1));
        let glyphs: Vec<_> = only.glyphs.iter().map(|g| (g.id.0, g.index)).collect();
        assert_eq!(glyphs, [(8, 2), (9, 0)]);
    }
}
