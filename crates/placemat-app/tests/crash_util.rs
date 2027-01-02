//! Shared by the crash report tests: reports as a crashed run leaves them, and the app's own
//! window looking there.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use gpui_kit::{TestAppContext, VisualTestContext};
use placemat_core::crash::{Place, Report, Thread, write};

use crate::ready;

pub const MINUTE: Duration = Duration::from_secs(60);

/// The report [`leave`] leaves.
pub fn report() -> Report {
    let place = Place::new("crates/placemat-core/src/board/load.rs", 210, 9);
    Report::new(Thread::Main, Some(place))
}

/// Leaves a report in `folder`, as a Placemat that crashed just now does.
pub fn leave(folder: &Path) {
    drop(write(folder, &report()).unwrap());
}

/// [`leave`] by a Placemat that crashed a minute ago, and so is surely gone.
pub fn leave_old(folder: &Path) {
    leave(folder);
    date(folder, SystemTime::now() - MINUTE);
}

/// Gives every file in `folder` the time `at`.
pub fn date(folder: &Path, at: SystemTime) {
    for name in files(folder) {
        let file = std::fs::File::options()
            .write(true)
            .open(folder.join(name))
            .unwrap();
        file.set_modified(at).unwrap();
    }
}

/// The names in `folder`, sorted; none when it is missing.
pub fn files(folder: &Path) -> Vec<String> {
    let files = std::fs::read_dir(folder).into_iter().flatten();
    let mut names: Vec<String> = files
        .map(|file| file.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// The app's window looking for reports in `crashes`, and for recovery copies in `copies` when one
/// is named, with the board at `path` opening, once it has settled.
pub fn window(
    cx: &mut TestAppContext,
    crashes: &Path,
    copies: Option<&Path>,
    path: Option<PathBuf>,
) -> VisualTestContext {
    let opening = cx.update(|cx| {
        placemat_app::theme::init_kit(cx);
        placemat_app::theme::install(cx);
        placemat_app::viewer::init(cx);
        if let Some(copies) = copies {
            placemat_app::recovery::init_in(cx, Some(copies.to_path_buf()));
        }
        placemat_app::crash::offer::init_in(cx, Some(crashes.to_path_buf()));
        placemat_app::app::start(cx, path)
    });
    cx.run_until_parked();
    let window = ready(opening).unwrap();
    let window = VisualTestContext::from_window(window, cx);
    window.run_until_parked();
    window
}
