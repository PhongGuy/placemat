//! The bundled hand font (Excalifont merged into one TTF and renamed; see
//! assets/fonts/hand/PROVENANCE.md) and which chars a bundled font has a glyph for.

/// The family name the bundled hand font registers under.
pub const HAND_FAMILY: &str = "Placemat Hand";
/// The bundled hand font, a TrueType file.
pub const HAND_TTF: &[u8] = include_bytes!("../../../assets/fonts/hand/PlacematHand-Regular.ttf");

/// Which chars a bundled font has a glyph for, read from its cmap rather than from a platform
/// that may report a placeholder glyph for a char the font lacks.
#[derive(Clone)]
#[non_exhaustive]
pub struct Coverage {
    face: Option<ttf_parser::Face<'static>>,
}

impl Coverage {
    /// Reads the cmap of the TrueType or OpenType font `ttf`. A font that does not parse covers
    /// every char, leaving the platform's advance to decide.
    pub fn new(ttf: &'static [u8]) -> Self {
        Self {
            face: ttf_parser::Face::parse(ttf, 0).ok(),
        }
    }

    /// Whether the font maps `c` to a glyph other than `.notdef`.
    pub fn covers(&self, c: char) -> bool {
        self.face
            .as_ref()
            .is_none_or(|f| f.glyph_index(c).is_some_and(|g| g.0 != 0))
    }
}

impl std::fmt::Debug for Coverage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Coverage")
            .field("parsed", &self.face.is_some())
            .finish()
    }
}
