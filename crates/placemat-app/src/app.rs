//! Startup: the main window's options and opening it.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use gpui_kit::component::TitleBar;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Pixels, TitlebarOptions, WindowBounds,
    WindowDecorations, WindowOptions, px, size,
};

use image::{ImageFormat, RgbaImage};

use crate::main_view::MainView;

/// The window's app id and X11 class: the stem and `StartupWMClass` of the installed
/// desktop entry.
pub const APP_ID: &str = "placemat-app";

/// The 256 px icon for X11's `_NET_WM_ICON`, decoded from the committed
/// `assets/icon/generated/png/256x256.png` on first use and shared after; None if it fails
/// to decode, and the window then opens without one.
pub fn window_icon() -> Option<Arc<RgbaImage>> {
    static ICON: OnceLock<Option<Arc<RgbaImage>>> = OnceLock::new();
    let png = include_bytes!("../../../assets/icon/generated/png/256x256.png");
    ICON.get_or_init(|| {
        image::load_from_memory_with_format(png, ImageFormat::Png)
            .ok()
            .map(|img| Arc::new(img.to_rgba8()))
    })
    .clone()
}

/// The smallest window, in logical pixels.
const MIN_WINDOW: (f32, f32) = (480., 320.);

/// The size the window asks for when the screen has room, in logical pixels.
const OPENING_WINDOW: (f32, f32) = (1280., 800.);

/// The window's first bounds: the opening size shrunk to fit `screen` but never below the
/// minimum, centred on `screen` with its top-left on it; at the origin with no screen.
pub fn initial_bounds(screen: Option<Bounds<Pixels>>) -> WindowBounds {
    let wanted = size(px(OPENING_WINDOW.0), px(OPENING_WINDOW.1));
    let least = size(px(MIN_WINDOW.0), px(MIN_WINDOW.1));
    WindowBounds::Windowed(match screen {
        Some(screen) => {
            let size = wanted.min(&screen.size).max(&least);
            // A window wider or taller than its screen hangs off the right and bottom, never
            // the left and top, so its title bar stays reachable.
            let centred = Bounds::centered_at(screen.center(), size);
            Bounds::new(centred.origin.max(&screen.origin), size)
        }
        None => Bounds::new(Default::default(), wanted),
    })
}

/// The visible bounds of the screen the window opens on: the primary display, or the
/// smallest display when the platform names no primary one (Wayland); None with no display.
pub fn screen_bounds(cx: &App) -> Option<Bounds<Pixels>> {
    cx.primary_display()
        .map(|d| d.visible_bounds())
        .or_else(|| {
            let screens: Vec<_> = cx.displays().iter().map(|d| d.visible_bounds()).collect();
            smallest(&screens)
        })
}

/// The smallest of `screens` by area, the safe guess when no screen is primary: a window
/// that fits it fits every other one. None when there are no screens.
fn smallest(screens: &[Bounds<Pixels>]) -> Option<Bounds<Pixels>> {
    let area = |b: &Bounds<Pixels>| f32::from(b.size.width) * f32::from(b.size.height);
    screens
        .iter()
        .copied()
        .min_by(|a, b| area(a).total_cmp(&area(b)))
}

/// The main window's options, built on the kit title bar's and titled "Placemat", opening
/// at `initial_bounds` on `screen`. On Linux the app draws its own title bar, so the
/// compositor does not add a second one.
pub fn window_options(screen: Option<Bounds<Pixels>>) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(initial_bounds(screen)),
        window_min_size: Some(size(px(MIN_WINDOW.0), px(MIN_WINDOW.1))),
        window_decorations: cfg!(target_os = "linux").then_some(WindowDecorations::Client),
        titlebar: Some(TitlebarOptions {
            title: Some("Placemat".into()),
            ..TitleBar::title_bar_options()
        }),
        app_id: Some(APP_ID.into()),
        icon: window_icon(),
        ..TitleBar::window_options()
    }
}

/// Opens the main window, opening the board at `path` into it when one is named, and returns
/// the open task; dropping it cancels the open. The caller has run `theme::init_kit` and
/// `theme::install`.
pub fn start(
    cx: &mut App,
    path: Option<PathBuf>,
) -> gpui_kit::Task<gpui_kit::Result<AnyWindowHandle>> {
    let opening = gpui_kit::open_window(window_options(screen_bounds(cx)), cx, |window, cx| {
        // X11 takes its window class only from this call, never from the options' app id.
        window.set_app_id(APP_ID);
        cx.new(|cx| MainView::new(window, path, cx))
    });
    // The caller wants only the handle, so the view is dropped once the window holds it.
    cx.spawn(async move |_| Ok(opening.await?.0))
}

/// The app-wide setup the binary runs after the theme: the recovery folder, the crash reports'
/// folder, the updater, the one quit hook and, on Linux, the app's own questions.
pub fn init(cx: &mut App) {
    crate::recovery::init(cx);
    crate::crash::offer::init(cx);
    crate::updates::init(cx);
    on_quit(cx);
    // Only here: a prompt builder takes questions away from GPUI's tests and the pilot's `dialog`.
    #[cfg(target_os = "linux")]
    crate::question::install(cx);
}

/// Registers the one quit hook, and marks the last window's close as the app's own quit. In the
/// hook's body a crash report that the app outlived is taken back first, then the recovery work
/// ends, then the staged update installs: that may start the next process, which would find the
/// report.
pub fn on_quit(cx: &mut App) {
    cx.on_app_quit(|cx| {
        crate::crash::hook::quit();
        // GPUI waits 200 ms at most for a quit future, so the work runs in this body.
        // The unsaved board is copied, and copies let go of are removed, before the install: that
        // can be cut short, and may start the next process.
        crate::recovery::quit(cx);
        crate::updates::quit(cx);
        async {}
    })
    .detach();
    // GPUI calls this before it quits after the last window, and not for the windows it drops
    // once a quit is under way, so the end of the session leaves no mark.
    cx.on_window_closed(|cx, _| {
        if cx.windows().is_empty() {
            crate::updates::mark_quit(cx);
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use gpui_kit::{Bounds, WindowBounds, point, px, size};

    use super::{MIN_WINDOW, initial_bounds, smallest};

    fn screen(x: f32, y: f32, w: f32, h: f32) -> Bounds<gpui_kit::Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
    }

    fn windowed(x: f32, y: f32, w: f32, h: f32) -> WindowBounds {
        WindowBounds::Windowed(screen(x, y, w, h))
    }

    #[test]
    fn with_no_screen_the_window_asks_for_1280_by_800_at_the_origin() {
        assert_eq!(initial_bounds(None), windowed(0., 0., 1280., 800.));
    }

    #[test]
    fn a_1366_by_768_screen_clamps_the_height_and_centres_the_window() {
        let got = initial_bounds(Some(screen(0., 0., 1366., 768.)));
        assert_eq!(got, windowed(43., 0., 1280., 768.));
    }

    #[test]
    fn a_screen_smaller_than_the_minimum_gets_the_minimum_size_at_its_origin() {
        let got = initial_bounds(Some(screen(0., 0., 400., 300.)));
        let (w, h) = MIN_WINDOW;
        assert_eq!(got, windowed(0., 0., w, h));
    }

    #[test]
    fn an_offset_screen_smaller_than_the_minimum_keeps_the_title_bar_on_it() {
        let got = initial_bounds(Some(screen(1920., 100., 400., 300.)));
        let (w, h) = MIN_WINDOW;
        assert_eq!(got, windowed(1920., 100., w, h));
    }

    #[test]
    fn no_screens_have_no_smallest() {
        assert_eq!(smallest(&[]), None);
    }

    #[test]
    fn the_smallest_screen_wins_even_when_it_comes_second() {
        let big = screen(0., 0., 2560., 1440.);
        let small = screen(2560., 0., 1366., 768.);
        assert_eq!(smallest(&[big, small]), Some(small));
    }

    #[test]
    fn a_2560_by_1440_screen_gets_1280_by_800_centred() {
        let got = initial_bounds(Some(screen(0., 0., 2560., 1440.)));
        assert_eq!(got, windowed(640., 320., 1280., 800.));
    }

    #[test]
    fn a_second_monitor_centres_the_window_within_its_own_bounds() {
        let got = initial_bounds(Some(screen(1920., 100., 1920., 1080.)));
        assert_eq!(got, windowed(1920. + 320., 100. + 140., 1280., 800.));
    }
}
