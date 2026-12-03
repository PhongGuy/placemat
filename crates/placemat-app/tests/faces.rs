//! Which face each family measures and paints in, and the bundled hand font in the platform's
//! own text system.

use std::borrow::Cow;
use std::sync::Arc;

use gpui_kit::{FontRun, PlatformTextSystem, TextSystem, font, px};
use placemat_app::theme::FONTS;
use placemat_app::viewer::measure::{Faces, GpuiMeasure, HAND_FACE, PLAIN_FACE};
use placemat_core::board::FontFamily;
use placemat_core::font::HAND_TTF;
use placemat_core::scene::TextMeasure;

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

/// The platform's real text system with the bundled fonts registered.
fn real_text() -> (Arc<dyn PlatformTextSystem>, Arc<TextSystem>) {
    let platform = gpui_kit::platform::current_platform(true).text_system();
    let text = Arc::new(TextSystem::new(Arc::clone(&platform)));
    let mut fonts: Vec<Cow<'static, [u8]>> = FONTS.iter().map(|f| Cow::Borrowed(*f)).collect();
    fonts.push(Cow::Borrowed(HAND_TTF));
    text.add_fonts(fonts).unwrap();
    (platform, text)
}

fn shaped(platform: &Arc<dyn PlatformTextSystem>, face: &str, line: &str, size: f32) -> f32 {
    let font_id = platform.font_id(&font(face.to_owned())).unwrap();
    let runs = [FontRun {
        len: line.len(),
        font_id,
    }];
    f32::from(platform.layout_line(line, px(size), &runs).width)
}

#[test]
fn the_bundled_hand_font_registers_under_its_family_name() {
    let (_, text) = real_text();
    let names = text.all_font_names();
    assert!(
        names.iter().any(|n| n == HAND_FACE),
        "{HAND_FACE} is not among {} families",
        names.len()
    );
    assert!(Faces::from_names(&names).hand_loaded());
}

#[test]
fn hand_measures_apart_from_normal_and_as_wide_as_it_shapes() {
    let (platform, text) = real_text();
    let m = GpuiMeasure::new(Arc::clone(&text), Faces::from_names(&text.all_font_names()));
    let line = "AVATAR Tower";
    let hand = m.line_width(line, 20.0, FontFamily::Hand);
    let normal = m.line_width(line, 20.0, FontFamily::Normal);
    assert!(
        (hand - normal).abs() > 1.0,
        "hand {hand} vs normal {normal}"
    );
    let painted = shaped(&platform, HAND_FACE, line, 20.0);
    assert!(
        (hand - painted).abs() <= 0.5,
        "measured {hand}, shaped {painted}"
    );
}

#[test]
fn a_char_the_hand_face_lacks_counts_one_em() {
    let (_, text) = real_text();
    let m = GpuiMeasure::new(Arc::clone(&text), Faces::from_names(&text.all_font_names()));
    assert_eq!(m.line_width("漢", 20.0, FontFamily::Hand), 20.0);
}

/// Not a check: the measure-versus-paint gap for scripts the hand face lacks and for a
/// decomposed accent, for the research note.
#[test]
#[ignore = "measurement, run by hand: cargo test -p placemat-app --test integration faces::fallback_gap -- --ignored --nocapture"]
fn fallback_gap() {
    let (platform, text) = real_text();
    let m = GpuiMeasure::new(Arc::clone(&text), Faces::from_names(&text.all_font_names()));
    for line in ["漢字のラベル", "مرحبا بالعالم", "e\u{301}te\u{301}", "été"] {
        let measured = m.line_width(line, 20.0, FontFamily::Hand);
        let painted = shaped(&platform, HAND_FACE, line, 20.0);
        let gap = (measured - painted) / painted * 100.0;
        println!("{line:?}: measured {measured:.2}, shaped {painted:.2}, gap {gap:+.1}%");
    }
}
