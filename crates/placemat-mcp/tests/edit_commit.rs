//! `edit_board` on disk, through an in-process client: what lands and reads back, what leaves
//! the file alone, and who wins when the file changes under an edit.

use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _, symlink};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use placemat_mcp::{McpOptions, WriteStep};
use rustix::io::Errno;
use serde_json::{Value, json};

use crate::common::{BOX, Harness};

/// `BOX` as Placemat writes it, so an edit changes nothing but what it was asked to.
fn written() -> String {
    let loaded = placemat_core::board::load(BOX.as_bytes()).unwrap();
    placemat_core::board::write(&loaded.board).unwrap()
}

fn edit(ops: Value) -> Value {
    json!({"path": "sub/a.board", "ops": ops})
}

fn on_disk(h: &Harness) -> String {
    std::fs::read_to_string(h.root().join("sub/a.board")).unwrap()
}

/// The names in `dir`, sorted: a temporary file left behind shows here.
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// The elements `read_board` answers for the board, by id.
async fn elements(h: &Harness) -> (Value, serde_json::Map<String, Value>) {
    let read = h.ok("read_board", json!({"path": "sub/a.board"})).await;
    let by_id = read["elements"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["id"].as_str().unwrap().to_owned(), e.clone()))
        .collect();
    (read, by_id)
}

fn moved() -> Value {
    json!([{"op": "move", "ids": ["a"], "dx": 10, "dy": 0}])
}

#[tokio::test]
async fn every_op_lands_in_one_write_and_reads_back_through_read_board() {
    let h = Harness::start(&[("sub/a.board", &written())]).await;
    let file = h.root().join("sub/a.board");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o640)).unwrap();
    let ops = json!([
        {"op": "add", "kind": "rect", "id": "api", "x": 400, "y": 0, "w": 120, "h": 80, "label": "API"},
        {"op": "add", "kind": "text", "id": "note", "x": 0, "y": 300, "content": "A note"},
        {"op": "add", "kind": "line", "id": "rule", "x": 0, "y": 500, "to": {"x": 300, "y": 500}},
        {"op": "add", "kind": "ellipse", "id": "spare", "x": 900, "y": 900},
        {"op": "connect", "from": {"id": "a"}, "to": {"id": "api"}, "label": "calls"},
        {"op": "move", "ids": ["api"], "dx": 50, "dy": 10},
        {"op": "place", "id": "a", "x": -20, "y": 30, "w": 220},
        {"op": "restyle", "ids": ["a", "api"], "stroke_colour": "#e03131", "fill_colour": "#ffc9c9"},
        {"op": "label", "id": "note", "text": "A better note"},
        {"op": "delete", "ids": ["spare"]},
    ]);
    let done = h.ok("edit_board", edit(ops)).await;
    let mut keys: Vec<&str> = done
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        ["changed", "count", "ids", "path", "revision", "warnings"]
    );
    assert_eq!(done["path"], "sub/a.board");
    assert_eq!(
        (&done["changed"], &done["count"]),
        (&json!(true), &json!(5))
    );
    assert_eq!(done["warnings"], json!([]));
    let arrow = done["ids"][4].as_str().unwrap().to_owned();
    assert_eq!(
        done["ids"],
        json!([
            "api", "note", "rule", "spare", arrow, null, null, null, null, null
        ])
    );
    // The revision answered is the one the next read gives, and the board holds what was asked.
    let (read, by_id) = elements(&h).await;
    assert_eq!(read["revision"], done["revision"]);
    assert_eq!(read["count"], 5);
    let fill = json!({"colour": "#ffc9c9", "style": "hachure"});
    assert_eq!(
        by_id["a"],
        json!({"id": "a", "kind": "rect", "x": -20, "y": 30, "w": 220, "h": 100,
               "fill": fill, "stroke": {"colour": "#e03131"}})
    );
    assert_eq!(
        by_id["api"],
        json!({"id": "api", "kind": "rect", "x": 450, "y": 10, "w": 120, "h": 80, "label": "API",
               "fill": fill, "stroke": {"colour": "#e03131"}})
    );
    assert_eq!(by_id["note"]["content"], "A better note");
    assert_eq!(by_id["rule"]["kind"], "line");
    assert_eq!(by_id[&arrow]["from"]["id"], "a");
    assert_eq!(by_id[&arrow]["to"]["id"], "api");
    assert_eq!(by_id[&arrow]["label"], "calls");
    assert!(!by_id.contains_key("spare"));
    // One replace: the file is what Placemat writes, keeps its mode, and no temporary file stays.
    let loaded = placemat_core::board::load(on_disk(&h).as_bytes()).unwrap();
    assert_eq!(
        placemat_core::board::write(&loaded.board).unwrap(),
        on_disk(&h)
    );
    assert_eq!(std::fs::metadata(&file).unwrap().mode() & 0o777, 0o640);
    assert_eq!(names(&h.root().join("sub")), ["a.board"]);
}

#[tokio::test]
async fn a_refused_call_leaves_the_file_byte_for_byte_and_no_temporary_file() {
    let h = Harness::start(&[("sub/a.board", BOX)]).await;
    let inode = std::fs::metadata(h.root().join("sub/a.board"))
        .unwrap()
        .ino();
    let add = json!({"op": "add", "kind": "rect", "x": 0, "y": 500});
    let rows = [
        (
            json!([add, {"op": "delete", "ids": ["gone"]}]),
            json!({"code": "invalid_op", "index": 1, "reason": "unknown_id", "field": "ids", "id": "gone"}),
        ),
        (
            json!([add, add, {"op": "label", "id": "a"}]),
            json!({"code": "invalid_op", "index": 2, "reason": "missing_field", "field": "text"}),
        ),
        (
            json!([{"op": "delete", "ids": ["a"]}, {"op": "add", "kind": "text", "x": 0, "y": 0, "content": " "}]),
            json!({"code": "invalid_op", "index": 1, "reason": "blank_text", "field": "content"}),
        ),
    ];
    for (ops, want) in rows {
        assert_eq!(
            h.error("edit_board", edit(ops.clone())).await,
            want,
            "{ops}"
        );
        assert_eq!(on_disk(&h), BOX, "{ops}");
        assert_eq!(names(&h.root().join("sub")), ["a.board"], "{ops}");
    }
    assert_eq!(
        std::fs::metadata(h.root().join("sub/a.board"))
            .unwrap()
            .ino(),
        inode
    );
}

#[tokio::test]
async fn a_call_that_changes_nothing_writes_nothing_even_to_a_hand_edited_board() {
    // A comment and a blank line Placemat would not write: any save would drop them.
    let by_hand = BOX.replacen("\n\n", "\n\n// drawn by hand\n\n", 1);
    assert_ne!(by_hand, written());
    let h = Harness::start(&[("sub/a.board", &by_hand)]).await;
    let before = std::fs::metadata(h.root().join("sub/a.board")).unwrap();
    let read = h.ok("read_board", json!({"path": "sub/a.board"})).await;
    let ops = json!([
        {"op": "move", "ids": ["a"], "dx": 0, "dy": 0},
        {"op": "place", "id": "a", "x": 0, "y": 0},
        {"op": "restyle", "ids": ["a"], "width": 2, "fill_colour": "none"},
    ]);
    let done = h.ok("edit_board", edit(ops)).await;
    assert_eq!(
        done,
        json!({"path": "sub/a.board", "revision": read["revision"], "changed": false,
               "ids": [null, null, null], "count": 1, "warnings": []})
    );
    assert_eq!(on_disk(&h), by_hand);
    let after = std::fs::metadata(h.root().join("sub/a.board")).unwrap();
    assert_eq!(
        (after.ino(), after.mtime_nsec()),
        (before.ino(), before.mtime_nsec())
    );
    assert_eq!(names(&h.root().join("sub")), ["a.board"]);
}

#[tokio::test]
async fn if_revision_must_name_the_bytes_on_disk_or_the_call_is_a_conflict() {
    let h = Harness::start(&[("sub/a.board", BOX)]).await;
    let first = h.ok("read_board", json!({"path": "sub/a.board"})).await;
    let with =
        |revision: &Value| json!({"path": "sub/a.board", "if_revision": revision, "ops": moved()});
    let done = h.ok("edit_board", with(&first["revision"])).await;
    assert_ne!(done["revision"], first["revision"]);
    let edited = on_disk(&h);
    // The old revision is stale now: the answer names the file's, and nothing is written.
    for stale in [
        first["revision"].clone(),
        json!(""),
        json!("not a revision"),
    ] {
        assert_eq!(
            h.error("edit_board", with(&stale)).await,
            json!({"code": "conflict", "revision": done["revision"]}),
            "{stale}"
        );
    }
    assert_eq!(on_disk(&h), edited);
    // The revision an edit answers is good for the next edit, and without one there is no check.
    let again = h.ok("edit_board", with(&done["revision"])).await;
    let read = h.ok("read_board", json!({"path": "sub/a.board"})).await;
    assert_eq!(read["revision"], again["revision"]);
    h.ok("edit_board", edit(moved())).await;
    assert_eq!(elements(&h).await.1["a"]["x"], 30);
}

#[tokio::test]
async fn a_board_this_build_cannot_write_or_load_is_refused_before_any_op() {
    let newer = BOX.replacen("version=1", "version=2", 1);
    let h = Harness::start(&[("sub/a.board", &newer), ("sub/bad.board", "not a board")]).await;
    // The op is one that would be refused, to show the board is checked first.
    let ops = json!([{"op": "delete", "ids": ["gone"]}]);
    assert_eq!(
        h.error("edit_board", edit(ops.clone())).await,
        json!({"code": "board_read_only"})
    );
    assert_eq!(on_disk(&h), newer);
    let error = h
        .error("edit_board", json!({"path": "sub/bad.board", "ops": ops}))
        .await;
    assert_eq!(error["code"], "load_failed");
    // A stale revision is said before either.
    let stale = json!({"path": "sub/a.board", "if_revision": "0000000000000000", "ops": moved()});
    assert_eq!(h.code("edit_board", stale).await, "conflict");
}

#[tokio::test]
async fn a_board_that_cannot_be_read_is_a_failed_write_and_not_a_failed_load() {
    let h = Harness::start(&[("sub/a.board", BOX)]).await;
    let file = h.root().join("sub/a.board");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000)).unwrap();
    // Root reads a file whatever its mode, so there is nothing to show when running as root.
    if std::fs::read(&file).is_ok() {
        return;
    }
    assert_eq!(
        h.error("edit_board", edit(moved())).await,
        json!({"code": "write_failed", "class": "denied"})
    );
    assert_eq!(names(&h.root().join("sub")), ["a.board"]);
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(on_disk(&h), BOX);
}

/// Makes `file` read-only; false when this user can write it all the same, as root can.
fn locked(file: &Path) -> bool {
    std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o444)).unwrap();
    std::fs::OpenOptions::new().write(true).open(file).is_err()
}

#[tokio::test]
async fn a_read_only_board_is_a_denied_write_before_anything_else_is_looked_at() {
    let h = Harness::start(&[("sub/a.board", BOX), ("sub/bad.board", "not a board")]).await;
    let file = h.root().join("sub/a.board");
    if !locked(&file) || !locked(&h.root().join("sub/bad.board")) {
        return;
    }
    let nothing = json!([{"op": "move", "ids": ["a"], "dx": 0, "dy": 0}]);
    let wrong = json!([{"op": "delete", "ids": ["gone"]}]);
    let rows = [
        ("an edit", edit(moved())),
        ("no change", edit(nothing)),
        ("a refused op", edit(wrong)),
        (
            "a stale revision",
            json!({"path": "sub/a.board", "if_revision": "0000000000000000", "ops": moved()}),
        ),
        (
            "a board that does not load",
            json!({"path": "sub/bad.board", "ops": moved()}),
        ),
    ];
    for (what, args) in rows {
        assert_eq!(
            h.error("edit_board", args).await,
            json!({"code": "write_failed", "class": "denied"}),
            "{what}"
        );
    }
    assert_eq!(on_disk(&h), BOX);
    assert_eq!(std::fs::metadata(&file).unwrap().mode() & 0o777, 0o444);
    assert_eq!(names(&h.root().join("sub")), ["a.board", "bad.board"]);
    // Reading it is no write.
    h.ok("read_board", json!({"path": "sub/a.board"})).await;
}

#[tokio::test]
async fn a_board_made_read_only_during_the_edit_is_a_denied_write() {
    for step in [WriteStep::TempCreate, WriteStep::Reopen] {
        let h = acting(step, |root| {
            locked(&root.join("sub/a.board"));
        })
        .await;
        let probe = h.root().join("probe");
        std::fs::write(&probe, "").unwrap();
        if !locked(&probe) {
            return;
        }
        assert_eq!(
            h.error("edit_board", edit(moved())).await,
            json!({"code": "write_failed", "class": "denied"}),
            "{step:?}"
        );
        assert_eq!(on_disk(&h), BOX, "{step:?}");
        assert_eq!(names(&h.root().join("sub")), ["a.board"], "{step:?}");
    }
}

#[tokio::test]
async fn a_folder_removed_before_the_walk_is_not_found_and_not_made_again() {
    let removed = |root: &Path| std::fs::remove_dir_all(root.join("sub")).unwrap();
    let h = acting(WriteStep::WalkOpen, removed).await;
    assert_eq!(
        h.error("edit_board", edit(moved())).await,
        json!({"code": "not_found"})
    );
    assert!(!h.root().join("sub").exists(), "the folder was made again");
}

#[tokio::test]
async fn a_path_that_names_no_board_is_refused_and_no_folder_is_made() {
    let h = Harness::start(&[("sub/a.board", BOX), ("sub/notes.txt", "x")]).await;
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("b.board"), BOX).unwrap();
    symlink(outside.path(), h.root().join("out")).unwrap();
    symlink(
        outside.path().join("b.board"),
        h.root().join("sub/far.board"),
    )
    .unwrap();
    let rows = [
        ("sub/none.board", "not_found"),
        ("missing/a.board", "not_found"),
        ("out/b.board", "not_found"),
        ("sub/far.board", "not_found"),
        ("sub/notes.txt", "invalid_path"),
        ("../a.board", "invalid_path"),
        ("/sub/a.board", "invalid_path"),
        ("sub", "invalid_path"),
    ];
    for (path, code) in rows {
        let args = json!({"path": path, "ops": moved()});
        assert_eq!(
            h.error("edit_board", args).await,
            json!({"code": code}),
            "{path}"
        );
    }
    assert!(!h.root().join("missing").exists(), "a folder was made");
    assert_eq!(
        std::fs::read_to_string(outside.path().join("b.board")).unwrap(),
        BOX
    );
    assert_eq!(names(outside.path()), ["b.board"]);
    // A link that stays inside the root is followed, as `read_board` follows it.
    symlink(h.root().join("sub/a.board"), h.root().join("near.board")).unwrap();
    let done = h
        .ok("edit_board", json!({"path": "near.board", "ops": moved()}))
        .await;
    assert_eq!(done["path"], "sub/a.board");
    assert!(h.root().join("near.board").is_symlink());
}

#[tokio::test]
async fn two_edits_of_one_revision_at_once_give_one_success_and_one_conflict() {
    let h = Harness::start(&[("sub/a.board", BOX)]).await;
    let read = h.ok("read_board", json!({"path": "sub/a.board"})).await;
    let args = json!({"path": "sub/a.board", "if_revision": read["revision"], "ops": moved()});
    let (one, two) = tokio::join!(
        h.call("edit_board", args.clone()),
        h.call("edit_board", args)
    );
    let (won, lost) = if one.is_error { (two, one) } else { (one, two) };
    assert!(
        !won.is_error && lost.is_error,
        "{} / {}",
        won.text,
        lost.text
    );
    assert_eq!(
        lost.body,
        json!({"error": {"code": "conflict", "revision": won.body["revision"]}})
    );
    assert_eq!(elements(&h).await.1["a"]["x"], 10);
}

/// A server whose write runs `act` the first time it reaches `step`.
async fn acting(step: WriteStep, act: impl Fn(&Path) + Send + Sync + 'static) -> Harness {
    let done = AtomicBool::new(false);
    let root = Arc::new(std::sync::OnceLock::<std::path::PathBuf>::new());
    let seen = Arc::clone(&root);
    let h = Harness::start_with(&[("sub/a.board", BOX)], move |o| {
        o.write_step_hook(move |at| {
            if at == step && !done.swap(true, Ordering::SeqCst) {
                act(seen.get().unwrap());
            }
            None
        })
    })
    .await;
    root.set(h.root().to_path_buf()).unwrap();
    h
}

/// What another program's save leaves: a board with one more blank line.
fn saved() -> String {
    format!("{BOX}\n")
}

#[tokio::test]
async fn a_save_by_another_program_before_the_rename_check_wins_and_the_edit_is_a_conflict() {
    // In place, as an editor writes, and by a rename, as the app and git do.
    for step in [
        WriteStep::TempCreate,
        WriteStep::TempSync,
        WriteStep::Reopen,
    ] {
        for by_rename in [false, true] {
            let save = move |root: &Path| {
                if by_rename {
                    std::fs::write(root.join("sub/other"), saved()).unwrap();
                    std::fs::rename(root.join("sub/other"), root.join("sub/a.board")).unwrap();
                } else {
                    std::fs::write(root.join("sub/a.board"), saved()).unwrap();
                }
            };
            let h = acting(step, save).await;
            let read = h.ok("read_board", json!({"path": "sub/a.board"})).await;
            let args =
                json!({"path": "sub/a.board", "if_revision": read["revision"], "ops": moved()});
            // The file changed after the comparison, so there is no revision to answer.
            let error = h.error("edit_board", args).await;
            assert_eq!(error, json!({"code": "conflict"}), "{step:?} {by_rename}");
            assert_eq!(on_disk(&h), saved(), "{step:?} {by_rename}");
            assert_eq!(
                names(&h.root().join("sub")),
                ["a.board"],
                "{step:?} {by_rename}"
            );
        }
    }
}

#[tokio::test]
async fn a_board_that_is_gone_or_no_longer_a_file_at_the_rename_check_is_a_conflict() {
    let removed = |root: &Path| std::fs::remove_file(root.join("sub/a.board")).unwrap();
    let h = acting(WriteStep::Reopen, removed).await;
    assert_eq!(
        h.error("edit_board", edit(moved())).await,
        json!({"code": "conflict"})
    );
    assert!(
        names(&h.root().join("sub")).is_empty(),
        "the edit brought the board back"
    );
    let linked = |root: &Path| {
        std::fs::rename(root.join("sub/a.board"), root.join("sub/kept")).unwrap();
        symlink(root.join("sub/kept"), root.join("sub/a.board")).unwrap();
    };
    let h = acting(WriteStep::Reopen, linked).await;
    assert_eq!(
        h.error("edit_board", edit(moved())).await,
        json!({"code": "conflict"})
    );
    assert_eq!(
        std::fs::read_to_string(h.root().join("sub/kept")).unwrap(),
        BOX
    );
    assert_eq!(names(&h.root().join("sub")), ["a.board", "kept"]);
}

#[tokio::test]
async fn a_save_between_the_rename_check_and_the_rename_is_replaced() {
    // The accepted gap: nothing compares after the last read, so the edit lands over the save.
    let save = |root: &Path| std::fs::write(root.join("sub/a.board"), saved()).unwrap();
    let h = acting(WriteStep::Rename, save).await;
    let done = h.ok("edit_board", edit(moved())).await;
    assert_eq!(done["changed"], true);
    let read = h.ok("read_board", json!({"path": "sub/a.board"})).await;
    assert_eq!(read["revision"], done["revision"]);
    assert_eq!(read["elements"][0]["x"], 10);
}

#[tokio::test]
async fn a_folder_that_moved_before_the_last_check_is_a_conflict_and_its_board_is_left_alone() {
    // The first is caught before a temporary file is made, the others before the comparison.
    for step in [
        WriteStep::InPlace,
        WriteStep::TempCreate,
        WriteStep::TempSync,
    ] {
        for how in ["within the root", "out of the root", "and was replaced"] {
            let outside = tempfile::tempdir().unwrap();
            let out = outside.path().join("sub");
            let to = {
                let out = out.clone();
                move |root: &Path| {
                    if how == "out of the root" {
                        out.clone()
                    } else {
                        root.join("elsewhere")
                    }
                }
            };
            let went = to.clone();
            let h = acting(step, move |root| {
                std::fs::rename(root.join("sub"), to(root)).unwrap();
                if how == "and was replaced" {
                    std::fs::create_dir(root.join("sub")).unwrap();
                    std::fs::write(root.join("sub/a.board"), BOX).unwrap();
                }
            })
            .await;
            // Nothing was written, so there is no revision to answer.
            let error = h.error("edit_board", edit(moved())).await;
            assert_eq!(error, json!({"code": "conflict"}), "{step:?} {how}");
            let mut folders = vec![went(h.root())];
            if how == "and was replaced" {
                folders.push(h.root().join("sub"));
            } else {
                assert!(!h.root().join("sub").exists(), "{step:?} {how}");
            }
            for folder in folders {
                let board = std::fs::read_to_string(folder.join("a.board")).unwrap();
                assert_eq!(board, BOX, "{step:?} {how}");
                assert_eq!(names(&folder), ["a.board"], "{step:?} {how}");
            }
        }
    }
}

#[tokio::test]
async fn a_folder_that_moved_after_the_last_check_answers_root_unavailable_and_keeps_the_edit() {
    // Moved between the check and the rename, which only the check after the rename sees, or
    // after the rename.
    for step in [WriteStep::Reopen, WriteStep::Rename, WriteStep::Confirm] {
        let moved_away =
            |root: &Path| std::fs::rename(root.join("sub"), root.join("elsewhere")).unwrap();
        let h = acting(step, moved_away).await;
        assert_eq!(
            h.error("edit_board", edit(moved())).await,
            json!({"code": "root_unavailable"}),
            "{step:?}"
        );
        // Nothing is taken back: the board went with its folder, edited.
        let read = h
            .ok("read_board", json!({"path": "elsewhere/a.board"}))
            .await;
        assert_eq!(read["elements"][0]["x"], 10, "{step:?}");
        assert_eq!(names(&h.root().join("elsewhere")), ["a.board"], "{step:?}");
    }
}

/// The two places a board can be: in a folder of the root, and directly in it.
const PLACES: [&str; 2] = ["sub/a.board", "a.board"];

/// Every step at which a test moves the served folder.
const MOVES: [WriteStep; 6] = [
    WriteStep::InPlace,
    WriteStep::TempCreate,
    WriteStep::TempSync,
    WriteStep::Reopen,
    WriteStep::Rename,
    WriteStep::Confirm,
];

/// Makes the folder `root` with `BOX` at `board` beneath it.
fn served_folder(root: &Path, board: &str) {
    let file = root.join(board);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, BOX).unwrap();
}

/// What stands under `root`: the text of `board`, when nothing else is in its folder.
fn alone(root: &Path, board: &str) -> String {
    let file = root.join(board);
    assert_eq!(names(file.parent().unwrap()), ["a.board"], "{board}");
    std::fs::read_to_string(file).unwrap()
}

/// Serves `up/served` of a temporary folder and edits `board` there, running `act` the first
/// time the write reaches `step`. `act` gets that temporary folder and a second, empty one to
/// move things to. Both come back with the answer.
async fn edit_while(
    board: &str,
    step: WriteStep,
    act: impl Fn(&Path, &Path) + Send + Sync + 'static,
) -> ([tempfile::TempDir; 2], Value) {
    let dirs = [(); 2].map(|()| tempfile::tempdir().unwrap());
    let [home, away] = [0, 1].map(|i| std::fs::canonicalize(dirs[i].path()).unwrap());
    let root = home.join("up/served");
    served_folder(&root, board);
    let done = AtomicBool::new(false);
    let h = Harness::start_with(&[], move |_| {
        McpOptions::new(root).write_step_hook(move |at| {
            if at == step && !done.swap(true, Ordering::SeqCst) {
                act(&home, &away);
            }
            None
        })
    })
    .await;
    let args = json!({"path": board, "ops": moved()});
    let answer = h.call("edit_board", args).await;
    (dirs, answer.body)
}

/// What is put at the served folder's path once that folder was moved away.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Left {
    Nothing,
    Folder,
    LinkToFolder,
}

/// Moves the served folder to `served` in `away` and leaves `left` at its path; a new folder,
/// linked to or not, holds a board equal to the one that was read.
fn move_root(home: &Path, away: &Path, board: &str, left: Left) {
    let root = home.join("up/served");
    std::fs::rename(&root, away.join("served")).unwrap();
    match left {
        Left::Nothing => {}
        Left::Folder => served_folder(&root, board),
        Left::LinkToFolder => {
            served_folder(&home.join("other"), board);
            symlink(home.join("other"), &root).unwrap();
        }
    }
}

/// Checks that what `move_root` left at the served folder's path is as it was put there.
fn left_alone(home: &Path, board: &str, left: Left) {
    let root = home.join("up/served");
    if left == Left::Nothing {
        assert!(!root.exists(), "the served folder was made again");
    } else {
        assert_eq!(alone(&root, board), BOX, "the replacement was written to");
    }
}

#[tokio::test]
async fn a_served_folder_that_moved_before_the_last_check_is_a_conflict_and_nothing_is_saved() {
    for board in PLACES {
        for step in &MOVES[..3] {
            for left in [Left::Nothing, Left::Folder, Left::LinkToFolder] {
                let case = format!("{board} {step:?} {left:?}");
                let act = move |home: &Path, away: &Path| move_root(home, away, board, left);
                let ([home, away], body) = edit_while(board, *step, act).await;
                assert_eq!(body, json!({"error": {"code": "conflict"}}), "{case}");
                assert_eq!(alone(&away.path().join("served"), board), BOX, "{case}");
                left_alone(home.path(), board, left);
            }
        }
    }
}

#[tokio::test]
async fn a_served_folder_that_moved_after_the_last_check_is_root_unavailable_and_keeps_the_edit() {
    for board in PLACES {
        for step in &MOVES[3..] {
            for left in [Left::Nothing, Left::Folder, Left::LinkToFolder] {
                let case = format!("{board} {step:?} {left:?}");
                let act = move |home: &Path, away: &Path| move_root(home, away, board, left);
                let ([home, away], body) = edit_while(board, *step, act).await;
                let want = json!({"error": {"code": "root_unavailable"}});
                assert_eq!(body, want, "{case}");
                let text = alone(&away.path().join("served"), board);
                assert!(text.contains("at 10 0"), "{case}: {text}");
                left_alone(home.path(), board, left);
            }
        }
    }
}

#[tokio::test]
async fn a_served_folder_moved_with_a_link_to_it_left_at_its_path_is_a_conflict() {
    for board in PLACES {
        for step in &MOVES[..3] {
            let act = |home: &Path, away: &Path| {
                std::fs::rename(home.join("up/served"), away.join("served")).unwrap();
                symlink(away.join("served"), home.join("up/served")).unwrap();
            };
            let ([_home, away], body) = edit_while(board, *step, act).await;
            let want = json!({"error": {"code": "conflict"}});
            assert_eq!(body, want, "{board} {step:?}");
            let text = alone(&away.path().join("served"), board);
            assert_eq!(text, BOX, "{board} {step:?}");
        }
    }
}

#[tokio::test]
async fn a_served_folder_still_reached_through_a_link_in_a_parents_place_is_edited() {
    for board in PLACES {
        for step in MOVES {
            let act = |home: &Path, away: &Path| {
                std::fs::rename(home.join("up"), away.join("up")).unwrap();
                symlink(away.join("up"), home.join("up")).unwrap();
            };
            let ([_home, away], body) = edit_while(board, step, act).await;
            assert_eq!(body["changed"], true, "{board} {step:?}: {body}");
            let text = alone(&away.path().join("up/served"), board);
            assert!(text.contains("at 10 0"), "{board} {step:?}: {text}");
        }
    }
}

#[tokio::test]
async fn a_board_nested_deeper_than_a_listing_reaches_is_edited() {
    let path = format!("{}a.board", "d/".repeat(20));
    let h = Harness::start(&[(&path, BOX)]).await;
    let done = h
        .ok("edit_board", json!({"path": path, "ops": moved()}))
        .await;
    assert_eq!(done["changed"], true);
}

#[tokio::test]
async fn a_failed_write_names_its_class_and_a_failed_folder_sync_is_unconfirmed() {
    let fault = Arc::new(std::sync::Mutex::new(None::<(WriteStep, Errno)>));
    let hook = {
        let fault = Arc::clone(&fault);
        move |at| {
            let fault = *fault.lock().unwrap();
            fault.and_then(|(step, errno)| (at == step).then(|| errno.raw_os_error()))
        }
    };
    let h = Harness::start_with(&[("sub/a.board", BOX)], |o| o.write_step_hook(hook)).await;
    let failed = |class: &str| json!({"code": "write_failed", "class": class});
    let rows = [
        (WriteStep::WalkOpen, Errno::ACCESS, failed("denied")),
        (WriteStep::TempCreate, Errno::ACCESS, failed("denied")),
        (WriteStep::TempWrite, Errno::NOSPC, failed("no_space")),
        (WriteStep::TempSync, Errno::IO, failed("io")),
        // The open that starts the rename check: a failure there is not a changed board.
        (WriteStep::Reopen, Errno::IO, failed("io")),
        (WriteStep::Reopen, Errno::ACCESS, failed("denied")),
        // A folder that cannot be looked for is not known to be in place.
        (WriteStep::InPlace, Errno::IO, json!({"code": "conflict"})),
        (WriteStep::Rename, Errno::IO, failed("io")),
        (
            WriteStep::Confirm,
            Errno::IO,
            json!({"code": "root_unavailable"}),
        ),
    ];
    for (step, errno, want) in rows {
        *fault.lock().unwrap() = Some((step, errno));
        std::fs::write(h.root().join("sub/a.board"), BOX).unwrap();
        assert_eq!(h.error("edit_board", edit(moved())).await, want, "{step:?}");
        assert_eq!(names(&h.root().join("sub")), ["a.board"], "{step:?}");
        // Only a failure after the rename leaves the edit behind.
        assert_eq!(on_disk(&h) == BOX, step != WriteStep::Confirm, "{step:?}");
    }
    *fault.lock().unwrap() = Some((WriteStep::SyncFolder, Errno::IO));
    let done = h.ok("edit_board", edit(moved())).await;
    assert_eq!(done["unconfirmed"], true);
    let read = h.ok("read_board", json!({"path": "sub/a.board"})).await;
    assert_eq!(read["revision"], done["revision"]);
}
