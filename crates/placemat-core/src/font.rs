//! The bundled fonts: the hand font (Excalifont merged into one TTF and renamed; see
//! assets/fonts/hand/PROVENANCE.md) and Inter Regular, which chars a bundled font has a glyph
//! for, and [`BundledMeasure`], which lays out and outlines text from their own tables.

use std::sync::LazyLock;

use ttf_parser::{Face, GlyphId, OutlineBuilder};
use unicode_general_category::{GeneralCategory, get_general_category};

use crate::board::FontFamily;
use crate::scene::{LINE_HEIGHT_EM, TextMeasure};
use crate::text::draws_nothing;

/// The family name the bundled hand font registers under.
pub const HAND_FAMILY: &str = "Placemat Hand";
/// The bundled hand font, a TrueType file.
pub const HAND_TTF: &[u8] = include_bytes!("../../../assets/fonts/hand/PlacematHand-Regular.ttf");
/// Inter Regular, the face Normal and Code text measure and paint in.
pub const INTER_REGULAR: &[u8] = include_bytes!("../../../assets/fonts/inter/Inter-Regular.ttf");

/// The em fraction a char of a script with no width of its own in [`missing_advance_em`] counts
/// for when the face has no glyph for it: the width of the CJK fallback faces that paint it.
pub const MISSING_ADVANCE_EM: f32 = 1.0;

/// The em fraction `c` counts for when the face has no glyph for it: 0 for a char that draws
/// nothing and for a mark set over the char before it, else about what a fallback font paints a
/// char of its Unicode block, else [`MISSING_ADVANCE_EM`]. Shared by every family.
pub fn missing_advance_em(c: char) -> f32 {
    let mark = matches!(
        get_general_category(c),
        GeneralCategory::NonspacingMark | GeneralCategory::EnclosingMark
    );
    if mark || draws_nothing(c) {
        return 0.0;
    }
    // Mean widths over sample lines, by whole blocks so a script's own digits and punctuation go
    // with it. Scripts that paint near 1 em, or vary too much, stay out.
    match c {
        // Arabic and its supplement.
        '\u{0600}'..='\u{06FF}' | '\u{0750}'..='\u{077F}' => 0.43,
        // Devanagari, Bengali, Gurmukhi, Gujarati.
        '\u{0900}'..='\u{0AFF}' => 0.50,
        // Hebrew; Thai and Lao.
        '\u{0590}'..='\u{05FF}' | '\u{0E00}'..='\u{0EFF}' => 0.53,
        // Telugu, Kannada.
        '\u{0C00}'..='\u{0CFF}' => 0.57,
        // Myanmar; Khmer.
        '\u{1000}'..='\u{109F}' | '\u{1780}'..='\u{17FF}' => 0.64,
        // Armenian; Georgian.
        '\u{0530}'..='\u{058F}' | '\u{10A0}'..='\u{10FF}' => 0.67,
        // Ethiopic.
        '\u{1200}'..='\u{137F}' => 0.72,
        _ => MISSING_ADVANCE_EM,
    }
}

/// The widest a fallback font paints one char, in em: an emoji.
const WIDEST_FALLBACK_EM: f32 = 1.25;
/// The most overhang a line is given, in em. A line kept for its overhang spends the frame's glyph
/// budget, so a long one must not reach the canvas from far outside it.
const OVERHANG_MAX_EM: f32 = 2.0;

/// How far past its measured width `line` is taken to paint in `family`, in em, at most
/// [`OVERHANG_MAX_EM`]; 0 for a line the face covers. A char of no width adds nothing, since it
/// paints over the one before it.
pub(crate) fn overhang_em(line: &str, family: FontFamily) -> f32 {
    line.chars()
        .filter(|c| !c.is_ascii() && !BundledMeasure.covers(*c, family))
        .map(missing_advance_em)
        .filter(|advance| *advance > 0.0)
        .map(|advance| WIDEST_FALLBACK_EM - advance)
        .sum::<f32>()
        .min(OVERHANG_MAX_EM)
}

/// Sum of per-char advances at `size`; a char whose advance is None (the face lacks it) counts
/// [`missing_advance_em`] of `size`.
pub fn advance_sum(line: &str, size: f32, advance: impl Fn(char) -> Option<f32>) -> f32 {
    line.chars()
        .map(|c| advance(c).unwrap_or_else(|| missing_advance_em(c) * size))
        .sum()
}

/// The cmap rule [`BundledMeasure`] reads: a glyph other than `.notdef`.
fn glyph_of(face: &Face<'_>, c: char) -> Option<GlyphId> {
    face.glyph_index(c).filter(|g| g.0 != 0)
}

/// Whether `face` has a glyph for `c`, read from its cmap rather than from a platform that may
/// report a placeholder glyph for a char the font lacks. A face that did not parse covers every
/// char, leaving the platform's advance to decide.
fn covers_in(face: Option<&Face<'_>>, c: char) -> bool {
    face.is_none_or(|f| glyph_of(f, c).is_some())
}

// Each face is parsed once; a face that fails to parse lacks every char.
static HAND_FACE: LazyLock<Option<Face<'static>>> = LazyLock::new(|| Face::parse(HAND_TTF, 0).ok());
static INTER_FACE: LazyLock<Option<Face<'static>>> =
    LazyLock::new(|| Face::parse(INTER_REGULAR, 0).ok());

/// Font units per em, and the ascent and descent in em, assumed when a face does not parse.
const FALLBACK_UNITS_PER_EM: u16 = 1000;
const FALLBACK_ASCENT_EM: f32 = 0.8;
const FALLBACK_DESCENT_EM: f32 = 0.2;

/// Layout and glyphs from the bundled faces' own tables: Hand in the hand face, Normal and
/// Code in Inter Regular. A face that fails to parse lacks every char.
// A unit marker, so not non_exhaustive: callers name it.
#[derive(Clone, Copy, Debug, Default)]
pub struct BundledMeasure;

impl BundledMeasure {
    fn face(self, family: FontFamily) -> Option<&'static Face<'static>> {
        match family {
            FontFamily::Hand => HAND_FACE.as_ref(),
            FontFamily::Normal | FontFamily::Code => INTER_FACE.as_ref(),
        }
    }

    /// The hmtx advance of `c` at `size` in `family`'s face, or None when the face lacks it.
    pub fn advance(self, c: char, size: f32, family: FontFamily) -> Option<f32> {
        let face = self.face(family)?;
        let advance = face.glyph_hor_advance(glyph_of(face, c)?)?;
        Some(f32::from(advance) * size / f32::from(face.units_per_em()))
    }

    /// Whether `family`'s face maps `c` to a glyph other than `.notdef`, read from the face
    /// parsed once. A face that does not parse covers every char, leaving the platform's
    /// advance to decide.
    pub fn covers(self, c: char, family: FontFamily) -> bool {
        covers_in(self.face(family), c)
    }

    /// The glyph id `family`'s face maps `c` to, never `.notdef`.
    pub fn glyph(self, c: char, family: FontFamily) -> Option<u16> {
        glyph_of(self.face(family)?, c).map(|g| g.0)
    }

    /// The font units per em of `family`'s face.
    pub fn units_per_em(self, family: FontFamily) -> u16 {
        self.face(family)
            .map_or(FALLBACK_UNITS_PER_EM, Face::units_per_em)
    }

    /// The baseline below a line's top at `size`: the face's ascender and descender centred in
    /// the line height, as GPUI places it.
    pub fn baseline(self, size: f32, family: FontFamily) -> f32 {
        let (ascent, descent) = self.face(family).map_or(
            (FALLBACK_ASCENT_EM * size, FALLBACK_DESCENT_EM * size),
            |f| {
                let em = |v: i16| f32::from(v) * size / f32::from(f.units_per_em());
                (em(f.ascender()), -em(f.descender()))
            },
        );
        (LINE_HEIGHT_EM * size - ascent - descent) / 2.0 + ascent
    }

    /// The outline of `glyph` in `family`'s face, in font units with y pointing down, or None
    /// when the glyph is blank or the face lacks it.
    pub fn outline(self, family: FontFamily, glyph: u16) -> Option<Vec<GlyphOp>> {
        let mut ops = Outline(Vec::new());
        self.face(family)?.outline_glyph(GlyphId(glyph), &mut ops)?;
        Some(ops.0)
    }
}

impl TextMeasure for BundledMeasure {
    fn line_width(&self, line: &str, size: f32, family: FontFamily) -> f32 {
        advance_sum(line, size, |c| self.advance(c, size, family))
    }

    fn line_height(&self, size: f32, _: FontFamily) -> f32 {
        LINE_HEIGHT_EM * size
    }
}

/// One outline command in font units, y pointing down.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GlyphOp {
    /// Starts a contour at (x, y).
    Move(f32, f32),
    /// A straight segment to (x, y).
    Line(f32, f32),
    /// A quadratic curve: control (x1, y1), then the end (x, y).
    Quad([f32; 4]),
    /// A cubic curve: controls (x1, y1) and (x2, y2), then the end (x, y).
    Cubic([f32; 6]),
    /// Closes the contour.
    Close,
}

/// Collects a glyph's outline, flipping the font's y-up units to the scene's y-down.
struct Outline(Vec<GlyphOp>);

impl OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.push(GlyphOp::Move(x, -y));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.0.push(GlyphOp::Line(x, -y));
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.0.push(GlyphOp::Quad([x1, -y1, x, -y]));
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.0.push(GlyphOp::Cubic([x1, -y1, x2, -y2, x, -y]));
    }

    fn close(&mut self) {
        self.0.push(GlyphOp::Close);
    }
}

#[cfg(test)]
mod tests {
    use ttf_parser::Face;

    use super::covers_in;

    #[test]
    fn a_font_that_does_not_parse_leaves_every_char_to_the_platform() {
        let broken = Face::parse(b"not a font", 0).ok();
        assert!(broken.is_none(), "the bytes must fail to parse");
        assert!(covers_in(broken.as_ref(), 'a'));
        assert!(covers_in(broken.as_ref(), '\u{3A9}'));
    }
}
