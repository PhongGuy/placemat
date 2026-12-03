//! Which face each family measures and paints in. The checks against the platform's own text
//! system are in platform_text.rs.

use placemat_app::viewer::measure::{Faces, HAND_FACE, PLAIN_FACE};
use placemat_core::board::FontFamily;

const FAMILIES: [FontFamily; 3] = [FontFamily::Hand, FontFamily::Normal, FontFamily::Code];

#[test]
fn hand_uses_the_hand_face_once_it_is_loaded() {
    let faces = Faces::from_names(&["Inter".to_owned(), HAND_FACE.to_owned()]);
    assert!(faces.hand_loaded());
    assert_eq!(faces.face(FontFamily::Hand), HAND_FACE);
    assert_eq!(faces.face(FontFamily::Normal), PLAIN_FACE);
    assert_eq!(faces.face(FontFamily::Code), PLAIN_FACE);
}

#[test]
fn a_hand_face_that_did_not_load_falls_back_to_inter_everywhere() {
    let missing = Faces::from_names(&["Inter".to_owned()]);
    assert!(!missing.hand_loaded());
    for f in FAMILIES {
        assert_eq!(missing.face(f), PLAIN_FACE, "{f:?}");
    }
    assert_eq!(
        Faces::default(),
        missing,
        "no global means the same as a failed load"
    );
}
