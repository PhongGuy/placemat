//! The kit's layout direction: Placemat stays left to right whatever the system language.

use gpui_kit::TestAppContext;
use gpui_kit::base::LayoutDirection;
use placemat_app::theme;

// The test scheduler never reads the locale, so a preset right-to-left global stands in for
// a system whose language reads right to left.
#[gpui_kit::test]
fn kit_init_pins_left_to_right_over_a_right_to_left_system(cx: &mut TestAppContext) {
    cx.update(|cx| {
        LayoutDirection::Rtl.set_global(cx);
        theme::init_kit(cx);
        assert_eq!(LayoutDirection::global(cx), LayoutDirection::Ltr);
    });
}
