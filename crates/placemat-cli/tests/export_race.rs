//! The output is judged twice: before the render, and again just before the image is written.
//! Each test settles the output, changes the folder as another program could during a long
//! render, and then asks for the second judgement and the write.

use std::fs;
use std::path::Path;

use placemat_cli::export::{Output, plan_output};

use crate::export_bin::{BOX, folder, names};
use crate::export_guards::make_read_only;

/// `sub/`, the board being exported, another board, a board stored as `plan.txt`, an old image.
fn files() -> tempfile::TempDir {
    folder(&[
        ("plan.board", BOX),
        ("other.board", BOX),
        ("plan.txt", BOX),
        ("old.png", "old"),
    ])
}

fn planned(dir: &Path, name: &str) -> Output {
    plan_output(&dir.join(name), &dir.join("plan.board")).unwrap()
}

/// Asserts that both the second judgement and the write refuse `output` as changed, and that
/// the write left the folder's entries and every board as they were.
fn refused(dir: &Path, output: &Output) {
    let want = format!(
        "{:?} changed while the image was being made; nothing was replaced",
        output.typed
    );
    let board = dir.join("plan.board");
    let before = names(dir);
    for result in [
        output.recheck(&board),
        output.write(&board, b"image").map(drop),
    ] {
        let refusal = result.expect_err("the changed output passed");
        assert_eq!(
            (refusal.to_string(), refusal.exit_code()),
            (want.clone(), 1),
            "the refusal is not the one for a changed output"
        );
    }
    assert_eq!(names(dir), before, "an entry was added or removed");
    for name in ["plan.board", "other.board", "plan.txt"] {
        assert_eq!(fs::read_to_string(dir.join(name)).unwrap(), BOX, "{name}");
    }
}

#[test]
fn the_path_to_write_is_settled_before_the_render() {
    let dir = files();
    let d = fs::canonicalize(dir.path()).unwrap();
    assert_eq!(planned(&d, "new.png").target, d.join("new.png"));
    assert_eq!(planned(&d, "old.png").target, d.join("old.png"));
    let dotted = d.join("sub").join("..").join("new.png");
    assert_eq!(planned(&d, "sub/../new.png").typed, dotted);
    assert_eq!(planned(&d, "sub/../new.png").target, d.join("new.png"));
}

#[cfg(unix)]
#[test]
fn a_link_that_exists_is_followed_once() {
    let dir = files();
    let d = fs::canonicalize(dir.path()).unwrap();
    std::os::unix::fs::symlink(d.join("old.png"), d.join("alias.png")).unwrap();
    let output = planned(&d, "alias.png");
    assert_eq!(output.target, d.join("old.png"));
    output.write(&d.join("plan.board"), b"image").unwrap();
    assert_eq!(fs::read(d.join("old.png")).unwrap(), b"image");
    assert!(
        fs::symlink_metadata(d.join("alias.png"))
            .unwrap()
            .is_symlink(),
        "the link was replaced"
    );
}

#[test]
fn an_output_nobody_touched_is_written() {
    let dir = files();
    let d = dir.path();
    let board = d.join("plan.board");
    for name in ["new.png", "old.png"] {
        let output = planned(d, name);
        assert!(output.recheck(&board).is_ok(), "{name}");
        let saved = output.write(&board, b"image").unwrap();
        assert_eq!(saved.bytes, 5, "{name}");
        assert_eq!(fs::read(d.join(name)).unwrap(), b"image", "{name}");
    }
    assert_eq!(
        names(d),
        [
            "new.png",
            "old.png",
            "other.board",
            "plan.board",
            "plan.txt",
            "sub"
        ]
    );
}

#[test]
fn a_plain_file_that_appeared_meanwhile_is_replaced() {
    let dir = files();
    let d = dir.path();
    let output = planned(d, "new.png");
    fs::write(d.join("new.png"), "someone else's").unwrap();
    output.write(&d.join("plan.board"), b"image").unwrap();
    assert_eq!(fs::read(d.join("new.png")).unwrap(), b"image");
}

#[test]
fn an_image_made_read_only_meanwhile_is_refused() {
    let dir = files();
    let d = dir.path();
    let output = planned(d, "old.png");
    make_read_only(&d.join("old.png"));
    refused(d, &output);
    assert_eq!(fs::read(d.join("old.png")).unwrap(), b"old");
}

#[test]
fn a_folder_that_appeared_meanwhile_is_refused() {
    let dir = files();
    let d = dir.path();
    let output = planned(d, "new.png");
    fs::create_dir(d.join("new.png")).unwrap();
    refused(d, &output);
}

#[cfg(unix)]
#[test]
fn a_new_name_that_became_a_link_is_refused() {
    use std::os::unix::fs::symlink;
    // To another board, to the board being exported, to a plain file, and to nothing.
    for aim in ["other.board", "plan.board", "old.png", "nowhere"] {
        let dir = files();
        let d = dir.path();
        let output = planned(d, "new.png");
        symlink(d.join(aim), d.join("new.png")).unwrap();
        refused(d, &output);
        assert_eq!(fs::read(d.join("old.png")).unwrap(), b"old", "{aim}");
    }
}

#[cfg(unix)]
#[test]
fn an_existing_image_swapped_for_a_link_is_refused() {
    let dir = files();
    let d = dir.path();
    let output = planned(d, "old.png");
    fs::remove_file(d.join("old.png")).unwrap();
    std::os::unix::fs::symlink(d.join("other.board"), d.join("old.png")).unwrap();
    refused(d, &output);
}

#[cfg(unix)]
#[test]
fn a_link_aimed_elsewhere_meanwhile_is_refused() {
    use std::os::unix::fs::symlink;
    let dir = files();
    let d = dir.path();
    symlink(d.join("old.png"), d.join("alias.png")).unwrap();
    let output = planned(d, "alias.png");
    fs::remove_file(d.join("alias.png")).unwrap();
    symlink(d.join("other.board"), d.join("alias.png")).unwrap();
    refused(d, &output);
    assert_eq!(fs::read(d.join("old.png")).unwrap(), b"old");
}

// The typed name still leads to the settled path, but that path is now the board's own file.
#[cfg(unix)]
#[test]
fn an_image_swapped_for_a_hard_link_to_the_board_is_refused() {
    let dir = files();
    let d = dir.path();
    let output = planned(d, "old.png");
    fs::remove_file(d.join("old.png")).unwrap();
    fs::hard_link(d.join("plan.board"), d.join("old.png")).unwrap();
    refused(d, &output);
}

#[cfg(unix)]
#[test]
fn a_folder_on_the_way_swapped_for_a_link_is_refused() {
    let dir = files();
    let d = dir.path();
    fs::create_dir(d.join("elsewhere")).unwrap();
    let output = planned(d, "sub/new.png");
    fs::remove_dir(d.join("sub")).unwrap();
    std::os::unix::fs::symlink(d.join("elsewhere"), d.join("sub")).unwrap();
    refused(d, &output);
    assert_eq!(names(&d.join("elsewhere")), [""; 0]);
}
