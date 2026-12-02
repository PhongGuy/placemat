//! The bundled hand font: Excalifont merged into one TTF and renamed; see
//! assets/fonts/hand/PROVENANCE.md.

/// The family name the bundled hand font registers under.
pub const HAND_FAMILY: &str = "Placemat Hand";
/// The bundled hand font, a TrueType file.
pub const HAND_TTF: &[u8] = include_bytes!("../../../assets/fonts/hand/PlacematHand-Regular.ttf");
