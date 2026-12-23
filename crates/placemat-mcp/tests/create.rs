//! `create_board` through an in-process client: the board it makes, the names it refuses, and
//! the tool list with and without `--read-only`.

use std::os::unix::fs::symlink;

use serde_json::json;

use crate::common::{BOX, Harness};

/// What a new board holds.
const EMPTY: &str = "placemat-board version=1\n";

#[tokio::test]
async fn a_new_board_is_empty_and_read_board_names_the_same_revision() {
    let h = Harness::start(&[]).await;
    let made = h
        .ok("create_board", json!({"path": "plans/q3/new.board"}))
        .await;
    let keys: Vec<&String> = made.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["path", "revision"]);
    assert_eq!(made["path"], "plans/q3/new.board");
    let on_disk = std::fs::read_to_string(h.root().join("plans/q3/new.board")).unwrap();
    assert_eq!(on_disk, EMPTY);
    let read = h
        .ok("read_board", json!({"path": "plans/q3/new.board"}))
        .await;
    assert_eq!(read["revision"], made["revision"]);
    assert_eq!((&read["count"], &read["elements"]), (&json!(0), &json!([])));
    assert_eq!(read["read_only"], false);
    let listed = h.ok("list_boards", json!({})).await;
    assert_eq!(
        listed["boards"],
        json!([{"path": "plans/q3/new.board", "bytes": EMPTY.len()}])
    );
}

#[tokio::test]
async fn a_name_that_is_taken_answers_exists_and_nothing_is_replaced() {
    let h = Harness::start(&[("a.board", BOX), ("sub/keep.txt", "x")]).await;
    let outside = tempfile::tempdir().unwrap();
    let target = outside.path().join("target.board");
    std::fs::write(&target, BOX).unwrap();
    std::fs::create_dir(h.root().join("folder.board")).unwrap();
    symlink(&target, h.root().join("link.board")).unwrap();
    symlink(
        outside.path().join("ghost.board"),
        h.root().join("dangling.board"),
    )
    .unwrap();
    symlink(h.root().join("a.board"), h.root().join("sub/near.board")).unwrap();
    for path in [
        "a.board",
        "folder.board",
        "link.board",
        "dangling.board",
        "sub/near.board",
    ] {
        let error = h.error("create_board", json!({"path": path})).await;
        assert_eq!(error, json!({"code": "exists"}), "{path}");
    }
    assert_eq!(
        std::fs::read_to_string(h.root().join("a.board")).unwrap(),
        BOX
    );
    assert_eq!(std::fs::read_to_string(&target).unwrap(), BOX);
    assert!(
        !outside.path().join("ghost.board").exists(),
        "made through a link"
    );
    assert!(h.root().join("folder.board").is_dir());
}

#[tokio::test]
async fn a_link_or_a_file_in_the_parent_path_gives_no_write() {
    let h = Harness::start(&[("a.board", BOX), ("real/keep.txt", "x")]).await;
    let outside = tempfile::tempdir().unwrap();
    symlink(outside.path(), h.root().join("out")).unwrap();
    symlink(h.root().join("real"), h.root().join("near")).unwrap();
    symlink(h.root().join("nowhere"), h.root().join("ghost")).unwrap();
    for path in [
        "out/new.board",
        "out/deeper/new.board",
        "near/new.board",
        "ghost/new.board",
        "a.board/new.board",
        "real/keep.txt/new.board",
    ] {
        let error = h.error("create_board", json!({"path": path})).await;
        assert_eq!(error, json!({"code": "not_found"}), "{path}");
    }
    assert!(std::fs::read_dir(outside.path()).unwrap().next().is_none());
    assert!(
        !h.root().join("real/new.board").exists(),
        "made through a link"
    );
    assert!(!h.root().join("nowhere").exists());
}

#[tokio::test]
async fn a_path_that_breaks_a_form_rule_or_is_too_deep_is_invalid_path() {
    let h = Harness::start(&[]).await;
    let deep = |folders: usize| format!("{}new.board", "d/".repeat(folders));
    for path in [
        "new",
        "new.txt",
        "new.board/",
        "/new.board",
        "../new.board",
        "a/../new.board",
        ".git/new.board",
        "a/.new.board",
        "a//new.board",
        "con/new.board",
        "a:b/new.board",
        "a\\new.board",
        &deep(16),
    ] {
        let error = h.error("create_board", json!({"path": path})).await;
        assert_eq!(error, json!({"code": "invalid_path"}), "{path:?}");
    }
    assert!(
        std::fs::read_dir(h.root()).unwrap().next().is_none(),
        "something was made"
    );
    // Sixteen components is as deep as `list_boards` looks.
    h.ok("create_board", json!({"path": deep(15)})).await;
    let listed = h.ok("list_boards", json!({})).await;
    assert_eq!(listed["boards"][0]["path"], deep(15));
    for args in [json!({}), json!({"path": 7}), json!({"path": null})] {
        assert_eq!(
            h.code("create_board", args.clone()).await,
            "invalid_arguments",
            "{args}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_creates_of_one_path_at_once_give_one_success_and_one_exists() {
    let h = Harness::start(&[]).await;
    for round in 0..20 {
        let args = json!({"path": format!("race/b{round}.board")});
        let (first, second) = tokio::join!(
            h.call("create_board", args.clone()),
            h.call("create_board", args.clone())
        );
        let (won, lost) = match (first.is_error, second.is_error) {
            (false, true) => (first, second),
            (true, false) => (second, first),
            _ => panic!("round {round}: {} and {}", first.text, second.text),
        };
        assert_eq!(
            lost.body,
            json!({"error": {"code": "exists"}}),
            "round {round}"
        );
        assert_eq!(won.body["path"], args["path"], "round {round}");
    }
}

#[tokio::test]
async fn read_only_serving_offers_no_write_tool_and_calling_one_is_a_protocol_error() {
    let h = Harness::start_with(&[("a.board", BOX)], |o| o.read_only(true)).await;
    let tools = h.tools().await;
    let names: Vec<&str> = tools.iter().map(|t| t.name.as_ref()).collect();
    assert_eq!(names, ["list_boards", "read_board", "render_board"]);
    let refused = h
        .try_call("create_board", json!({"path": "new.board"}))
        .await;
    assert!(refused.is_err(), "create_board answered under --read-only");
    assert!(!h.root().join("new.board").exists());
    // The server is still there, and still reads.
    assert_eq!(
        h.ok("read_board", json!({"path": "a.board"})).await["count"],
        1
    );
}

#[tokio::test]
async fn a_hidden_character_or_an_overlong_name_in_any_part_is_invalid_path_and_makes_nothing() {
    let h = Harness::start(&[]).await;
    let paths = [
        "ok/a\u{200B}b/new.board".to_owned(),
        "ok/new\u{202E}draob.board".to_owned(),
        "ok/\u{200D}x/new.board".to_owned(),
        "ok/ x/new.board".to_owned(),
        "ok/a\tb/new.board".to_owned(),
        "ok/\u{FE0F}x/new.board".to_owned(),
        "ok/a\u{200F}b/new.board".to_owned(),
        "ok/a\u{FFFE}b/new.board".to_owned(),
        format!("ok/{}/new.board", "f".repeat(256)),
        format!("ok/{}.board", "n".repeat(236)),
    ];
    for path in paths {
        let error = h.error("create_board", json!({"path": path})).await;
        assert_eq!(
            error,
            json!({"code": "invalid_path"}),
            "{}",
            path.escape_unicode()
        );
    }
    assert!(
        std::fs::read_dir(h.root()).unwrap().next().is_none(),
        "something was made"
    );
    // The longest names that pass make a board that edit_board can change.
    let longest = format!("{}/{}.board", "f".repeat(255), "n".repeat(235));
    h.ok("create_board", json!({"path": longest})).await;
    let ops = json!([{"op": "add", "kind": "rect", "x": 0, "y": 0, "w": 10, "h": 10}]);
    let done = h
        .ok("edit_board", json!({"path": longest, "ops": ops}))
        .await;
    assert_eq!(done["changed"], true);
    // Names joined the way real scripts and emoji join them make boards too.
    for path in [
        "\u{0645}\u{06CC}\u{200C}\u{062E}\u{0648}\u{0627}\u{0647}\u{0645}/new.board",
        "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}.board",
        "\u{2764}\u{FE0F}/new.board",
    ] {
        h.ok("create_board", json!({"path": path})).await;
        assert!(h.root().join(path).is_file(), "{}", path.escape_unicode());
    }
}

#[tokio::test]
async fn a_board_in_a_folder_with_a_hidden_character_is_read_listed_and_edited_but_none_is_made_there()
 {
    let h = Harness::start(&[("a\u{200B}b/keep.board", BOX)]).await;
    let error = h
        .error("create_board", json!({"path": "a\u{200B}b/new.board"}))
        .await;
    assert_eq!(error, json!({"code": "invalid_path"}));
    assert!(!h.root().join("a\u{200B}b/new.board").exists(), "made");
    let read = h
        .ok("read_board", json!({"path": "a\u{200B}b/keep.board"}))
        .await;
    assert_eq!(read["count"], 1);
    let listed = h.ok("list_boards", json!({})).await;
    assert_eq!(
        listed["boards"],
        json!([{"path": "a\u{200B}b/keep.board", "bytes": BOX.len()}])
    );
    let ops = json!([{"op": "move", "ids": ["a"], "dx": 10, "dy": 0}]);
    let done = h
        .ok(
            "edit_board",
            json!({"path": "a\u{200B}b/keep.board", "ops": ops}),
        )
        .await;
    assert_eq!(done["changed"], true);
}
