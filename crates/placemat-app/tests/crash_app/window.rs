//! A panic in a window's drawing and in its event handling, where a window can be opened. The
//! system calls both, through other functions than those that run tasks.

use std::path::Path;
use std::time::Duration;

use gpui_kit::{
    AppContext as _, Context, IntoElement, Render, Subscription, Window, WindowOptions, div, px,
    size,
};

use crate::child::{Ended, note, play};
use crate::start::{note_panics, run};

/// How long the child is watched after its window was told to draw or to change its size.
const PATIENCE: Duration = Duration::from_secs(10);

/// What the window panics in.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    Drawing,
    Event,
}

struct Pane {
    fault: Fault,
    /// Off until the window is open: its first drawing is made by the task that opens it.
    armed: bool,
    _resized: Subscription,
}

impl Render for Pane {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        if self.armed && self.fault == Fault::Drawing {
            panic!("in drawing");
        }
        div()
    }
}

/// Opens a window that panics at `fault`, and ends the process by itself if that did not.
pub fn panics(dir: &Path, fault: Fault) {
    let at = dir.to_path_buf();
    run(
        gpui_kit::application(),
        dir,
        |_| {},
        async move |cx| {
            let opening = cx.update(|cx| {
                cx.open_window(WindowOptions::default(), move |window, cx| {
                    cx.new(|cx| Pane {
                        fault,
                        armed: false,
                        _resized: cx.observe_window_bounds(window, |pane: &mut Pane, _, _| {
                            if pane.armed && pane.fault == Fault::Event {
                                panic!("in an event");
                            }
                        }),
                    })
                })
            });
            let window = match opening.await {
                Ok(window) => window,
                Err(e) => {
                    note(&at, &format!("no window: {e}"));
                    cx.update(|cx| cx.quit());
                    return;
                }
            };
            note(&at, "opened");
            // On a thread of its own, since a panic that is caught may leave the app stuck.
            std::thread::spawn(move || {
                std::thread::sleep(PATIENCE);
                note(&at, "lived on");
                std::process::exit(0);
            });
            let told = window.update(cx, |pane, window, _| {
                pane.armed = true;
                match pane.fault {
                    Fault::Drawing => window.refresh(),
                    Fault::Event => window.resize(size(px(500.), px(400.))),
                }
            });
            told.unwrap();
        },
    );
}

pub fn drawing(dir: &Path) {
    note_panics(dir);
    panics(dir, Fault::Drawing);
}

pub fn event(dir: &Path) {
    note_panics(dir);
    panics(dir, Fault::Event);
}

/// Plays `scene`, whose window panics with `text`. `None` when no window opened or the system never
/// called it, which is said aloud, because nothing is proved then.
pub fn seen(scene: &str, text: &str) -> Option<Ended> {
    let os = std::env::consts::OS;
    if cfg!(target_os = "linux") {
        // Headless windows are never called there, and a real one needs a display.
        println!("NOT CHECKED: {scene} on {os}, where tests have no display");
        return None;
    }
    let ended = play(scene);
    if ended.noted(&format!("panic: {text}")) {
        return Some(ended);
    }
    assert!(ended.status.success(), "it ended before the panic");
    let opened = ended.noted("opened");
    // The test of the copy at the quit opens one on the same runner.
    assert!(opened || !cfg!(target_os = "macos"), "no window on macOS");
    let why = if opened {
        "the system never called the window"
    } else {
        "no window opened"
    };
    println!("NOT CHECKED: {scene} on {os}: {why}. Check it by hand.");
    None
}

/// Fails unless the panic either ended the app as a failure or left it alive to the end.
fn ended_or_lived(scene: &str, text: &str) {
    let Some(ended) = seen(scene, text) else {
        return;
    };
    let lived = ended.noted("lived on");
    assert_eq!(ended.status.success(), lived, "{}", ended.status);
    println!(
        "{scene}: the app {}",
        if lived { "lived on" } else { "ended" }
    );
}

pub fn a_panic_in_drawing_reaches_the_hook() {
    ended_or_lived("window::drawing", "in drawing");
}

pub fn a_panic_in_an_event_reaches_the_hook() {
    ended_or_lived("window::event", "in an event");
}
