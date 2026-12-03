//! Text measurement for scene layout, backed by GPUI's text system so labels lay out at the
//! widths they paint at, and the mapping from a font family to the face it measures and paints in.

use std::sync::Arc;

use gpui_kit::{FontId, TextSystem, font, px};
use placemat_core::board::FontFamily;
use placemat_core::scene::TextMeasure;

/// Line height as a multiple of the font size, for layout and for painting labels.
pub const LINE_HEIGHT_EM: f32 = 1.25;

/// The face hand text and labels paint in, once it is registered.
pub const HAND_FACE: &str = placemat_core::font::HAND_FAMILY;
/// The face Normal and Code paint in, and Hand when the hand face did not load.
pub const PLAIN_FACE: &str = "Inter";

/// The em fraction a char counts for when the face has no glyph for it: the width of the CJK
/// fallback faces that paint it. Shared by every family.
const MISSING_ADVANCE_EM: f32 = 1.0;

/// Which faces registered. The default has no hand face, so every family maps to Inter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Faces {
    hand: bool,
}

impl Faces {
    /// The faces given the text system's family names.
    pub fn from_names(names: &[String]) -> Faces {
        Faces {
            hand: names.iter().any(|n| n == HAND_FACE),
        }
    }

    /// Whether the hand face registered.
    pub fn hand_loaded(self) -> bool {
        self.hand
    }

    /// The face `family` measures and paints in.
    pub fn face(self, family: FontFamily) -> &'static str {
        match family {
            FontFamily::Hand if self.hand => HAND_FACE,
            FontFamily::Hand | FontFamily::Normal | FontFamily::Code | _ => PLAIN_FACE,
        }
    }
}

impl gpui_kit::Global for Faces {}

/// Measures lines through GPUI's text system, each family in the face `Faces` maps it to.
pub struct GpuiMeasure {
    text: Arc<TextSystem>,
    faces: Faces,
    hand: FontId,
    plain: FontId,
}

impl GpuiMeasure {
    /// A measurer over `text`, resolving one font per face in `faces`.
    pub fn new(text: Arc<TextSystem>, faces: Faces) -> Self {
        let hand = text.resolve_font(&font(faces.face(FontFamily::Hand)));
        let plain = text.resolve_font(&font(PLAIN_FACE));
        Self {
            text,
            faces,
            hand,
            plain,
        }
    }
}

impl TextMeasure for GpuiMeasure {
    // Measure in the same face the painter shapes the family in, so layout and paint agree.
    fn line_width(&self, line: &str, size: f32, family: FontFamily) -> f32 {
        let font = if self.faces.face(family) == HAND_FACE {
            self.hand
        } else {
            self.plain
        };
        // Advances scale linearly with size, so world units in give world units out.
        advance_sum(line, size, |c| {
            self.text
                .advance(font, px(size), c)
                .ok()
                .map(|s| s.width.into())
        })
    }

    fn line_height(&self, size: f32, _: FontFamily) -> f32 {
        LINE_HEIGHT_EM * size
    }
}

/// Sum of per-char advances at `size`; a char whose advance is None counts 1 em (`size`).
pub fn advance_sum(line: &str, size: f32, advance: impl Fn(char) -> Option<f32>) -> f32 {
    line.chars()
        .map(|c| advance(c).unwrap_or(MISSING_ADVANCE_EM * size))
        .sum()
}
