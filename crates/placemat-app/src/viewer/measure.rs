//! The faces the canvas paints text in: which of the bundled ones registered, and the mapping
//! from a font family to its face. Layout itself uses core's measure, as exports do.

use placemat_core::board::FontFamily;

pub use placemat_core::scene::LINE_HEIGHT_EM;

/// The face hand text and labels paint in, once it is registered.
pub const HAND_FACE: &str = placemat_core::font::HAND_FAMILY;
/// The face Normal and Code paint in, and Hand when the hand face did not load.
pub const PLAIN_FACE: &str = "Inter";

/// Which faces registered. The default has no hand face, so every family maps to Inter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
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

    /// The face `family` paints in.
    pub fn face(self, family: FontFamily) -> &'static str {
        match family {
            FontFamily::Hand if self.hand => HAND_FACE,
            FontFamily::Hand | FontFamily::Normal | FontFamily::Code | _ => PLAIN_FACE,
        }
    }
}

impl gpui_kit::Global for Faces {}
