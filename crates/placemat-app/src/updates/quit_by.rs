//! Who is ending the app. GPUI's quit hook gives no reason, so the app marks each quit it asks for.

use gpui_kit::{App, Global};

/// Who asked for the quit in progress.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuitBy {
    /// Quit, Restart now or the last window closing.
    App,
    /// Anything else, such as the end of the session.
    System,
}

/// Present once the app has chosen to quit. Apart from `Updater`, which does not exist when
/// checks are off.
struct Marked;

impl Global for Marked {}

/// Records that the app is quitting by its own choice.
pub fn mark_quit(cx: &mut App) {
    cx.set_global(Marked);
}

/// Quits the app by its own choice. A bare `cx.quit()` counts as the system's, so new code
/// quits through here.
pub fn quit_app(cx: &mut App) {
    mark_quit(cx);
    cx.quit();
}

/// Who is ending the app: `System` until a quit is marked.
pub fn quit_by(cx: &App) -> QuitBy {
    if cx.has_global::<Marked>() {
        QuitBy::App
    } else {
        QuitBy::System
    }
}
