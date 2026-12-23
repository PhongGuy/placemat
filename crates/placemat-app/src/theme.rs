//! Installs the bundled fonts and the Placemat light and dark themes into gpui-kit's global
//! `Theme`, and keeps the kit's mode on the one the OS window appearance asks for.

use std::borrow::Cow;

use gpui_kit::component::{Theme, ThemeMode, ThemeRegistry};
use gpui_kit::{App, Window, WindowAppearance};
use placemat_core::font::INTER_REGULAR;

use crate::console;
use crate::viewer::measure::Faces;

/// The shipped theme set: one dark and one light theme.
pub const THEME_JSON: &str = include_str!("../assets/theme/placemat.json");
/// The name of the shipped dark theme.
pub const DARK: &str = "Placemat Dark";
/// The name of the shipped light theme.
pub const LIGHT: &str = "Placemat Light";
/// The bundled TrueType fonts: Inter Regular, Medium, SemiBold and Italic.
pub const FONTS: [&[u8]; 4] = [
    INTER_REGULAR,
    include_bytes!("../../../assets/fonts/inter/Inter-Medium.ttf"),
    include_bytes!("../../../assets/fonts/inter/Inter-SemiBold.ttf"),
    include_bytes!("../../../assets/fonts/inter/Inter-Italic.ttf"),
];

/// Initializes gpui-kit with the layout pinned left to right. Every entry point (the binary,
/// the pilot host, test rigs) starts the kit through here.
pub fn init_kit(cx: &mut App) {
    // Placemat has no right-to-left layout yet, so the direction is set before the kit would
    // take it from the system language and mirror only its own parts.
    gpui_kit::base::LayoutDirection::Ltr.set_global(cx);
    gpui_kit::init(cx);
}

/// Registers the bundled fonts (Inter and the hand face) and themes, sets the `Faces` global
/// to the faces that loaded, and makes the themes the kit's light and dark themes. Fonts or a
/// theme that fail to load leave the system fonts or the kit default and log to stderr; calling
/// it again changes nothing.
pub fn install(cx: &mut App) {
    // Fonts go first so the theme reload below already resolves "Inter" on the first frame.
    let fonts = FONTS
        .iter()
        .copied()
        .chain([placemat_core::font::HAND_TTF])
        .map(Cow::Borrowed)
        .collect();
    if let Err(err) = cx.text_system().add_fonts(fonts) {
        console::err(format_args!(
            "placemat: bundled fonts failed to register ({err}); using system fonts"
        ));
    }
    // Record which faces the text system now knows, so measure and paint fall back alike.
    let faces = Faces::from_names(&cx.text_system().all_font_names());
    if !faces.hand_loaded() {
        console::err("placemat: the bundled hand font did not register; hand text uses Inter");
    }
    cx.set_global(faces);
    if let Err(err) = ThemeRegistry::global_mut(cx).load_themes_from_str(THEME_JSON) {
        console::err(format_args!(
            "placemat: the bundled theme failed to load: {err}"
        ));
        return;
    }
    let themes = ThemeRegistry::global(cx).themes();
    let (dark, light) = (themes.get(DARK).cloned(), themes.get(LIGHT).cloned());
    Theme::update(cx, |t| {
        if let Some(dark) = dark {
            t.dark_theme = dark;
        }
        if let Some(light) = light {
            t.light_theme = light;
        }
    });
    // `change` reloads the current mode's config even when the mode is unchanged.
    Theme::change(Theme::global(cx).mode, None, cx);
}

/// Puts the kit in the mode `os` asks for. A mode change refreshes every window, so it
/// happens only on a difference.
pub fn follow(os: WindowAppearance, window: &mut Window, cx: &mut App) {
    let mode = ThemeMode::from(os);
    if Theme::global(cx).mode != mode {
        Theme::change(mode, Some(window), cx);
    }
}
