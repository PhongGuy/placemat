//! The Placemat desktop app.

// A release build links as a Windows GUI program so no console opens beside the window;
// debug builds keep the console for their logs.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![cfg_attr(
    not(test),
    deny(clippy::print_stdout, clippy::print_stderr, clippy::dbg_macro)
)]

use placemat_app::launch::{self, Launch};
use placemat_app::{console, crash};
use placemat_core::update::Os;

fn main() {
    // The command line is settled before GPUI starts, so help, version and a bad argument all
    // answer without a display.
    let path = match launch::parse(std::env::args_os().skip(1)) {
        Ok(Launch::Help) => return console::out(launch::usage("placemat-app")),
        Ok(Launch::Version) => {
            return console::out(format_args!("placemat-app {}", env!("CARGO_PKG_VERSION")));
        }
        Ok(Launch::Open { path }) => path,
        // A launch kind this binary does not know yet opens the empty window.
        Ok(_) => None,
        Err(e) => {
            console::err(format_args!(
                "placemat: {e}\n\n{}",
                launch::usage("placemat-app")
            ));
            std::process::exit(2);
        }
    };
    let path = launch::board_to_open(path, Os::current(), |v| std::env::var_os(v));
    // GPUI waits forever for a Linux display that is not there, so say so and stop.
    #[cfg(target_os = "linux")]
    if !launch::has_display(|v| std::env::var_os(v)) {
        console::err("placemat needs a graphical display (WAYLAND_DISPLAY or DISPLAY is not set)");
        std::process::exit(1);
    }
    // Before GPUI, so that a panic in its own start is reported too.
    crash::hook::install(crash::offer::folder());
    gpui_kit::application()
        .with_assets(placemat_app::ui::AppAssets)
        .run(|cx| {
            placemat_app::theme::init_kit(cx);
            placemat_app::theme::install(cx);
            placemat_app::viewer::init(cx);
            placemat_app::app::init(cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    placemat_app::updates::quit_app(cx);
                }
            })
            .detach();
            // The window opens on a later turn of the loop; the task is held until it resolves,
            // since dropping it would cancel the open.
            let opening = placemat_app::app::start(cx, path);
            cx.spawn(async move |cx| match opening.await {
                Ok(_) => cx.update(|cx| cx.activate(true)),
                Err(e) => {
                    console::err(format_args!("placemat: {e}"));
                    cx.update(placemat_app::updates::quit_app);
                }
            })
            .detach();
        });
}
