//! The last copy through the platform's own quit: a child app with an unsaved board calls
//! `cx.quit()`, which on macOS sends `terminate:`, and only its quit hook can have made the copy
//! that is there afterwards. Runs without the default harness, since the app must run on the main
//! thread, and does nothing on other systems, where no window can be counted on.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use placemat_core::board::{Board, Boxed, Element, ElementId, Kind, Point, Seed, Size, ZKey, load};
use placemat_core::recovery::{Keeper, Origin, Status};

/// Names the recovery folder to the child, and makes this program the child.
const FOLDER: &str = "PLACEMAT_TEST_QUIT_FOLDER";

/// How long the child may take, a cold start of the window included.
const LIFE: Duration = Duration::from_secs(60);

fn board() -> Board {
    let mut board = Board::new();
    board
        .insert(Element::new(
            ElementId::new("b1").unwrap(),
            Seed::new(1).unwrap(),
            ZKey::new("a1").unwrap(),
            Kind::Rect(Boxed::new(Point::new(0, 0), Size::new(200, 100))),
        ))
        .unwrap();
    board
}

/// The copies in `folder`, sorted.
fn copies(folder: &Path) -> Vec<PathBuf> {
    let files = std::fs::read_dir(folder).unwrap();
    let mut copies: Vec<PathBuf> = files.map(|file| file.unwrap().path()).collect();
    copies.retain(|path| path.extension().is_some_and(|e| e == "board"));
    copies.sort();
    copies
}

/// Opens the one copy in `folder` by hand, which makes an unsaved board with a copy of its own.
/// Removes that one and quits at once, before a turn could write it again.
fn child(folder: PathBuf) {
    let [opened] = copies(&folder).try_into().unwrap();
    gpui_kit::application()
        .with_assets(placemat_app::ui::AppAssets)
        .run(move |cx| {
            placemat_app::theme::init_kit(cx);
            placemat_app::theme::install(cx);
            placemat_app::viewer::init(cx);
            placemat_app::recovery::init_in(cx, Some(folder.clone()));
            placemat_app::app::on_quit(cx);
            let opening = placemat_app::app::start(cx, Some(opened.clone()));
            cx.spawn(async move |cx| {
                opening.await.expect("no window");
                loop {
                    let own = copies(&folder).into_iter().find(|copy| *copy != opened);
                    if let Some(own) = own {
                        std::fs::write(folder.join("own"), own.to_str().unwrap()).unwrap();
                        std::fs::remove_file(&own).unwrap();
                        cx.update(|cx| cx.quit());
                        return;
                    }
                    let wait = cx.background_executor().timer(Duration::from_millis(20));
                    wait.await;
                }
            })
            .detach();
        });
}

/// A child process, killed when dropped so that a failed test leaves none behind.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn a_quit_nobody_was_asked_about_leaves_a_copy() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("recovery");
    let keeper = Keeper::new(Some(folder.clone()));
    let copied = keeper.finish(Some((board(), Origin::default())), LIFE);
    assert_eq!(copied, Status::Idle, "no copy to open");
    drop(keeper);

    let mut command = Command::new(std::env::current_exe().unwrap());
    let mut child = Running(command.env(FOLDER, &folder).spawn().unwrap());
    let deadline = Instant::now() + LIFE;
    let ended = loop {
        if let Some(ended) = child.0.try_wait().unwrap() {
            break ended;
        }
        assert!(Instant::now() < deadline, "the child never quit");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(ended.success(), "{ended:?}");
    let own = std::fs::read_to_string(folder.join("own")).expect("the child had no copy");
    let copy = std::fs::read(&own).expect("the quit made no copy");
    let whole = load(&copy).unwrap().board == board();
    assert!(whole, "the copy holds another board");
}

fn main() {
    if let Some(folder) = std::env::var_os(FOLDER) {
        return child(folder.into());
    }
    if cfg!(target_os = "macos") {
        a_quit_nobody_was_asked_about_leaves_a_copy();
        println!("test result: ok. 1 passed");
    } else {
        println!("test result: ok. 0 passed; this check needs macOS");
    }
}
