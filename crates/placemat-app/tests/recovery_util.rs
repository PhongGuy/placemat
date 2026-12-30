//! Shared by the recovery tests: copies made through the core in a fresh folder, and the app's own
//! window looking there.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui_kit::test::{ElementSnapshot, TestWindowExt as _};
use gpui_kit::{
    Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, TestAppContext, VisualTestContext, point,
    px,
};
use placemat_core::board::{
    Board, Boxed, Element, ElementId, Kind, Point, Seed, Size, ZKey, load, read_file_stamped,
    save_bytes_exact, write,
};
use placemat_core::recovery::{Keeper, Origin, Status, scan};

use crate::ready;

const LONG: Duration = Duration::from_secs(20);

/// Waits until `done`, failing after 20 s.
pub fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + LONG;
    while !done() {
        assert!(Instant::now() < deadline, "never happened: {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// A board of `n` boxes side by side.
pub fn boxes(n: i32) -> Board {
    let mut board = Board::new();
    for i in 1..=n {
        board
            .insert(Element::new(
                ElementId::new(&format!("b{i}")).unwrap(),
                Seed::new(1).unwrap(),
                ZKey::new(&format!("a{i}")).unwrap(),
                Kind::Rect(Boxed::new(Point::new(i * 300, 0), Size::new(200, 100))),
            ))
            .unwrap();
    }
    board
}

/// The origin of a board whose file was called `name` but cannot be named any more.
pub fn named(name: &str) -> Origin {
    let mut origin = Origin::default();
    origin.name = Some(name.to_owned());
    origin
}

/// The origin of the board in the file `path`, as that is now.
pub fn from_file(path: &Path) -> Origin {
    let (_, base) = read_file_stamped(path).unwrap();
    Origin::of_file(path.to_path_buf(), base.target().to_path_buf(), base)
}

/// Leaves a copy of `board` in `folder` as a Placemat that was killed does. Returns its path.
pub fn leave(folder: &Path, board: Board, origin: Origin) -> PathBuf {
    let before = copies(folder);
    let keeper = Keeper::new(Some(folder.to_path_buf()));
    let copied = keeper.finish(Some((board, origin)), LONG);
    assert_eq!(copied, Status::Idle, "no copy was made");
    drop(keeper);
    let mut made = copies(folder);
    made.retain(|copy| !before.contains(copy));
    let [copy] = made.try_into().unwrap();
    until("the keeper lets go of its lock", || is_free(&copy));
    copy
}

/// Leaves a copy named `name` as made `time` seconds into 1970, in the entry `digit` repeated.
pub fn leave_at(folder: &Path, digit: char, name: &str, time: u64) -> PathBuf {
    let copy = folder.join(format!("{}.board", String::from(digit).repeat(16)));
    let text = write(&boxes(1)).unwrap()
        + &format!(
            "// placemat-recovery {{\"version\":1,\"name\":\"{name}\",\"path\":null,\
             \"target\":null,\"base\":null,\"time\":{time}}}\n"
        );
    put(&copy, &text);
    copy
}

/// Writes `text` to `path`, whose folder is made if it is missing.
pub fn put(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    save_bytes_exact(path, text.as_bytes(), || true).unwrap();
}

/// The copies in `folder`, sorted.
pub fn copies(folder: &Path) -> Vec<PathBuf> {
    let files = std::fs::read_dir(folder).into_iter().flatten();
    let mut copies: Vec<PathBuf> = files.map(|file| file.unwrap().path()).collect();
    copies.retain(|path| path.extension().is_some_and(|e| e == "board"));
    copies.sort();
    copies
}

/// Whether nobody holds the lock of `copy`.
pub fn is_free(copy: &Path) -> bool {
    let lock = std::fs::File::open(copy.with_extension("lock")).unwrap();
    lock.try_lock().is_ok()
}

/// What another window's look into `folder` would offer now.
pub fn free_names(folder: &Path) -> Vec<String> {
    let offers = scan(folder).unwrap().offers;
    offers
        .iter()
        .map(|found| found.name().unwrap_or("").to_owned())
        .collect()
}

/// The app's window looking for copies in `folder`, with the board at `path` open when one is
/// named, once it has settled.
pub fn window(cx: &mut TestAppContext, folder: &Path, path: Option<PathBuf>) -> VisualTestContext {
    window_in(cx, Some(folder.to_path_buf()), path)
}

/// Keeps the quit that ends every test from making `folder` again when the test has removed the
/// folder it was in.
fn no_copy_in_a_removed(folder: Option<&Path>, cx: &mut TestAppContext) {
    let there = |path: &&Path| path.exists();
    let Some(root) = folder.and_then(|folder| folder.ancestors().find(there)) else {
        return;
    };
    let (root, own) = (root.to_path_buf(), cx.clone());
    cx.on_quit(move || {
        if !root.exists() {
            own.update(|cx| placemat_app::recovery::init_in(cx, None));
        }
    });
}

/// [`window`] on a system that may name no folder.
pub fn window_in(
    cx: &mut TestAppContext,
    folder: Option<PathBuf>,
    path: Option<PathBuf>,
) -> VisualTestContext {
    no_copy_in_a_removed(folder.as_deref(), cx);
    let opening = cx.update(|cx| {
        placemat_app::theme::init_kit(cx);
        placemat_app::theme::install(cx);
        placemat_app::viewer::init(cx);
        placemat_app::recovery::init_in(cx, folder);
        placemat_app::app::on_quit(cx);
        placemat_app::app::start(cx, path)
    });
    cx.run_until_parked();
    let window = ready(opening).unwrap();
    let window = VisualTestContext::from_window(window, cx);
    window.run_until_parked();
    window
}

/// The element `id`, if it is on screen now.
pub fn shown(window: &mut VisualTestContext, id: &'static str) -> Option<ElementSnapshot> {
    window.run_until_parked();
    window.update(|window, cx| {
        window.render_frame(cx);
        window.try_find(id)
    })
}

/// The accessible name of the element `id`; empty when it is not on screen.
pub fn label(window: &mut VisualTestContext, id: &'static str) -> String {
    let element = shown(window, id);
    let label = element.and_then(|element| element.label().map(ToString::to_string));
    label.unwrap_or_default()
}

/// Clicks the button `id` and lets what it starts settle.
pub fn click(window: &mut VisualTestContext, id: &'static str) {
    window.update(|window, cx| window.click(id, cx));
    window.run_until_parked();
}

/// The second half of a double click on the button `id`, whose first half pressed something else
/// in its place.
pub fn second_click(window: &mut VisualTestContext, id: &'static str) {
    let position = shown(window, id).unwrap().bounds().center();
    window.simulate_event(MouseDownEvent {
        position,
        modifiers: Modifiers::default(),
        button: MouseButton::Left,
        click_count: 2,
        first_mouse: false,
    });
    window.simulate_event(MouseUpEvent {
        position,
        modifiers: Modifiers::default(),
        button: MouseButton::Left,
        click_count: 2,
    });
    window.run_until_parked();
}

/// Lets `time` pass on the app's clock.
pub fn pass(window: &VisualTestContext, time: Duration) {
    window.executor().advance_clock(time);
    window.run_until_parked();
}

/// How many shapes the board in `path` has.
pub fn shapes(path: &Path) -> usize {
    load(&std::fs::read(path).unwrap()).unwrap().board.len()
}

/// Makes a new board and draws one rectangle on it, so that it is unsaved.
pub fn draw(window: &mut VisualTestContext) {
    window.simulate_keystrokes("secondary-n");
    draw_box(window);
}

/// Draws one rectangle on the shown board.
pub fn draw_box(window: &mut VisualTestContext) {
    window.simulate_keystrokes("r");
    let (from, to) = (point(px(300.), px(300.)), point(px(420.), px(380.)));
    window.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
    window.simulate_mouse_move(to, MouseButton::Left, Modifiers::default());
    window.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
    window.run_until_parked();
}

/// The window's title once what was started has settled.
pub fn title(window: &mut VisualTestContext) -> String {
    window.run_until_parked();
    window.update(|window, cx| window.render_frame(cx));
    window.window_title().unwrap_or_default()
}

/// Sets the permissions of `path`.
#[cfg(unix)]
pub fn mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// Makes the entry of `copy` one that cannot be locked. Returns its lock file.
#[cfg(unix)]
pub fn bar(copy: &Path) -> PathBuf {
    let lock = copy.with_extension("lock");
    std::fs::write(&lock, "").unwrap();
    mode(&lock, 0o0);
    lock
}
