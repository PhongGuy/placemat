//! `list_boards` through the client: order, what is never listed, `under`, and the result and
//! size caps.

use serde_json::{Value, json};

use crate::common::{BOX, Harness};

async fn listed(h: &Harness, args: Value) -> (Vec<String>, bool) {
    let body = h.ok("list_boards", args).await;
    let paths = body["boards"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["path"].as_str().unwrap().to_owned())
        .collect();
    (paths, body["truncated"].as_bool().unwrap())
}

#[tokio::test]
async fn boards_come_breadth_first_in_byte_order_with_their_sizes() {
    let h = Harness::start(&[
        ("b.board", BOX),
        ("a.board", "x"),
        // Upper case sorts before lower case in byte order. Not `B.board`, which is the same
        // file as `b.board` on Windows.
        ("C.board", ""),
        ("x.BOARD", BOX),
        ("readme.md", "x"),
        ("z/a.board", BOX),
        ("m/k.board", BOX),
        ("m/notes.txt", "x"),
        ("m/n/deep.board", BOX),
    ])
    .await;
    let size = BOX.len();
    let want = json!({
        "boards": [
            {"path": "C.board", "bytes": 0},
            {"path": "a.board", "bytes": 1},
            {"path": "b.board", "bytes": size},
            {"path": "x.BOARD", "bytes": size},
            {"path": "m/k.board", "bytes": size},
            {"path": "z/a.board", "bytes": size},
            {"path": "m/n/deep.board", "bytes": size},
        ],
        "truncated": false,
    });
    assert_eq!(h.ok("list_boards", json!({})).await, want);
    assert_eq!(
        h.ok("list_boards", json!({})).await,
        want,
        "an untruncated answer repeats"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn hidden_malformed_and_linked_entries_are_never_listed() {
    use std::os::unix::ffi::OsStrExt as _;
    use std::os::unix::fs::symlink;
    let h = Harness::start(&[
        ("ok.board", BOX),
        (".git/x.board", BOX),
        (".hidden.board", BOX),
        ("sub/.h/x.board", BOX),
        ("con.board", BOX),
        ("NUL/x.board", BOX),
        ("a:b.board", BOX),
        ("dot.board.", BOX),
        ("sp.board ", BOX),
        ("dir./x.board", BOX),
        ("sub2/in.board", BOX),
        ("dir.board/in.board", BOX),
    ])
    .await;
    let root = h.root().to_path_buf();
    symlink(root.join("ok.board"), root.join("link.board")).unwrap();
    symlink(root.join("sub2"), root.join("linkdir")).unwrap();
    let made = std::process::Command::new("mkfifo")
        .arg(root.join("pipe.board"))
        .status()
        .unwrap();
    assert!(made.success(), "mkfifo failed");
    // Not every file system takes a name that is not UTF-8; where it does, it is skipped.
    let _ = std::fs::write(
        root.join(std::ffi::OsStr::from_bytes(b"caf\xff.board")),
        BOX,
    );
    let (paths, truncated) = listed(&h, json!({})).await;
    assert_eq!(paths, ["ok.board", "dir.board/in.board", "sub2/in.board"]);
    assert!(!truncated);
}

#[tokio::test]
async fn under_lists_one_folder_with_paths_from_the_root() {
    let h = Harness::start(&[
        ("a.board", BOX),
        ("notes.txt", "x"),
        ("sub/deep.board", BOX),
        ("sub/more/x.board", BOX),
        (".git/x.board", BOX),
    ])
    .await;
    let (paths, _) = listed(&h, json!({"under": "sub"})).await;
    assert_eq!(paths, ["sub/deep.board", "sub/more/x.board"]);
    let (paths, _) = listed(&h, json!({"under": "sub/more"})).await;
    assert_eq!(paths, ["sub/more/x.board"]);
    for under in ["", ".git", "../x", "/tmp", "sub/", "sub\\more", "con"] {
        assert_eq!(
            h.code("list_boards", json!({"under": under})).await,
            "invalid_path",
            "{under:?}"
        );
    }
    for under in ["nope", "a.board", "notes.txt", "sub/nope"] {
        assert_eq!(
            h.code("list_boards", json!({"under": under})).await,
            "not_found",
            "{under:?}"
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn under_follows_a_link_only_inside_the_root() {
    use std::os::unix::fs::symlink;
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("b.board"), BOX).unwrap();
    let h = Harness::start(&[("sub/deep.board", BOX)]).await;
    symlink(outside.path(), h.root().join("outdir")).unwrap();
    symlink(h.root().join("sub"), h.root().join("subalias")).unwrap();
    assert_eq!(
        h.code("list_boards", json!({"under": "outdir"})).await,
        "not_found"
    );
    let (paths, _) = listed(&h, json!({"under": "subalias"})).await;
    assert_eq!(paths, ["sub/deep.board"]);
}

#[cfg(unix)]
#[tokio::test]
async fn a_folder_that_cannot_be_read_is_skipped() {
    use std::os::unix::fs::PermissionsExt as _;
    let h = Harness::start(&[
        ("a.board", BOX),
        ("locked/in.board", BOX),
        ("z/b.board", BOX),
    ])
    .await;
    let locked = h.root().join("locked");
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    // Root reads it all the same; then there is nothing to test.
    let skipped = std::fs::read_dir(&locked).is_err();
    let answer = listed(&h, json!({})).await;
    let under = h.code("list_boards", json!({"under": "locked"})).await;
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    if skipped {
        assert_eq!(
            answer,
            (vec!["a.board".to_owned(), "z/b.board".to_owned()], false)
        );
        assert_eq!(under, "not_found");
    }
}

#[tokio::test]
async fn more_than_500_boards_are_truncated() {
    let h = Harness::start(&[]).await;
    for i in 0..501 {
        std::fs::write(h.root().join(format!("b{i:03}.board")), "").unwrap();
    }
    let (paths, truncated) = listed(&h, json!({})).await;
    assert_eq!(paths.len(), 500);
    assert_eq!(
        (paths[0].as_str(), paths[499].as_str()),
        ("b000.board", "b499.board")
    );
    assert!(truncated);
}

#[tokio::test]
async fn the_answer_ends_before_the_board_that_would_pass_64_kib_escaped() {
    const ANSWER_BYTES: usize = 65_536;
    // Each override is 3 bytes raw and 6 as `\u202e`: the 500 boards fit raw, not escaped.
    let h = Harness::start(&[]).await;
    let level = "\u{202e}".repeat(10);
    let deep = [level.as_str(); 3].join("/");
    std::fs::create_dir_all(h.root().join(&deep)).unwrap();
    for i in 0..500 {
        std::fs::write(h.root().join(format!("{deep}/b{i:03}.board")), "").unwrap();
    }
    let answer = h.call("list_boards", json!({})).await;
    assert!(!answer.is_error, "{}", answer.text);
    let sent = answer.text.split('\n').nth(2).unwrap().len();
    assert!(sent <= ANSWER_BYTES, "the answer is {sent} bytes");
    assert_eq!(answer.body["truncated"], true);
    let boards = answer.body["boards"].as_array().unwrap();
    assert!((1..500).contains(&boards.len()), "{}", boards.len());
    for (i, board) in boards.iter().enumerate() {
        assert_eq!(board["path"], format!("{deep}/b{i:03}.board"));
    }
    // Every entry here is the same size: its raw JSON, 3 more bytes per override, and a comma.
    let one = boards[0].to_string().len() + 3 * 30 + 1;
    assert!(
        sent + one > ANSWER_BYTES,
        "{sent} bytes left room for one more"
    );
}

#[tokio::test]
async fn every_listed_path_is_one_read_board_accepts() {
    let h = Harness::start(&[
        ("a.board", BOX),
        ("x.BOARD", BOX),
        ("dir.board/in.board", BOX),
        ("s/t/u.board", BOX),
    ])
    .await;
    let (paths, _) = listed(&h, json!({})).await;
    assert_eq!(paths.len(), 4, "{paths:?}");
    for path in paths {
        let body = h.ok("read_board", json!({"path": path})).await;
        assert_eq!(body["path"], path.as_str());
    }
}

/// Runs icacls on `path`, which it takes without a `\\?\` prefix; the rule must take.
#[cfg(windows)]
fn icacls(path: &std::path::Path, args: &[&str]) {
    let path = path.to_string_lossy();
    let out = std::process::Command::new("icacls")
        .arg(path.strip_prefix(r"\\?\").unwrap_or(&path))
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "icacls {args:?}: {out:?}");
}

#[cfg(windows)]
#[tokio::test]
async fn a_board_whose_acl_denies_its_data_is_listed_and_answers_load_failed_io() {
    let h = Harness::start(&[("a.board", BOX), ("denied.board", BOX)]).await;
    let path = h.root().join("denied.board");
    let user = std::env::var("USERNAME").unwrap();
    // `(RD)` denies the data alone; the listing still reads the attributes.
    icacls(&path, &["/deny", &format!("{user}:(RD)")]);
    let answer = listed(&h, json!({})).await;
    let read = h.error("read_board", json!({"path": "denied.board"})).await;
    icacls(&path, &["/remove:d", &user]);
    let want = vec!["a.board".to_owned(), "denied.board".to_owned()];
    assert_eq!(answer, (want, false));
    assert_eq!(read, json!({"code": "load_failed", "class": "io"}));
}

#[cfg(windows)]
#[tokio::test]
async fn a_board_whose_acl_denies_every_read_right_is_left_out_of_a_listing() {
    let h = Harness::start(&[("a.board", BOX), ("denied.board", BOX)]).await;
    let path = h.root().join("denied.board");
    let user = std::env::var("USERNAME").unwrap();
    // `(R)` denies the attributes too, and the listing cannot tell what it may not look at.
    icacls(&path, &["/deny", &format!("{user}:(R)")]);
    let answer = listed(&h, json!({})).await;
    icacls(&path, &["/remove:d", &user]);
    assert_eq!(answer, (vec!["a.board".to_owned()], false));
    // The rule was what hid it.
    let (paths, _) = listed(&h, json!({})).await;
    assert_eq!(paths, ["a.board", "denied.board"]);
}

#[cfg(windows)]
#[tokio::test]
async fn a_board_held_share_none_is_listed_and_answers_load_failed_io() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let h = Harness::start(&[("a.board", BOX), ("held.board", BOX)]).await;
    let holder = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(h.root().join("held.board"))
        .unwrap();
    let answer = listed(&h, json!({})).await;
    let read = h.error("read_board", json!({"path": "held.board"})).await;
    drop(holder);
    let want = vec!["a.board".to_owned(), "held.board".to_owned()];
    assert_eq!(answer, (want, false));
    assert_eq!(read, json!({"code": "load_failed", "class": "io"}));
}

#[cfg(windows)]
#[tokio::test]
async fn hidden_malformed_and_linked_entries_are_never_listed_on_windows() {
    use std::os::windows::fs::{symlink_dir, symlink_file};
    let h = Harness::start(&[
        ("ok.board", BOX),
        ("UP.BOARD", BOX),
        ("notes.txt", "x"),
        (".git/x.board", BOX),
        (".hidden.board", BOX),
        ("sub/.h/x.board", BOX),
        ("sub2/in.board", BOX),
        ("dir.board/in.board", BOX),
        ("a/b/c/deep.board", BOX),
    ])
    .await;
    let root = h.root().to_path_buf();
    // The canonical root carries `\\?\`, so these names are made exactly as written.
    std::fs::write(root.join("con.board"), BOX).unwrap();
    std::fs::create_dir(root.join("NUL")).unwrap();
    std::fs::write(root.join("NUL").join("x.board"), BOX).unwrap();
    std::fs::write(root.join("dot.board."), BOX).unwrap();
    std::fs::write(root.join("sp.board "), BOX).unwrap();
    std::fs::create_dir(root.join("dir.")).unwrap();
    std::fs::write(root.join("dir.").join("x.board"), BOX).unwrap();
    let want = [
        "UP.BOARD",
        "ok.board",
        "dir.board/in.board",
        "sub2/in.board",
        "a/b/c/deep.board",
    ];
    assert_eq!(
        listed(&h, json!({})).await,
        (owned(&want), false),
        "no links"
    );
    let target = crate::common::plain(&root);
    symlink_file(target.join("ok.board"), root.join("link.board")).unwrap();
    symlink_dir(target.join("sub2"), root.join("linkdir")).unwrap();
    crate::common::junction(&root.join("junction"), &root.join("sub2"));
    assert_eq!(listed(&h, json!({})).await, (owned(&want), false), "links");
}

#[cfg(windows)]
fn owned(paths: &[&str]) -> Vec<String> {
    paths.iter().map(|p| (*p).to_owned()).collect()
}

#[cfg(windows)]
#[tokio::test]
async fn under_follows_a_link_only_inside_the_root_on_windows() {
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("b.board"), BOX).unwrap();
    let h = Harness::start(&[("sub/deep.board", BOX)]).await;
    crate::common::junction(&h.root().join("outdir"), outside.path());
    crate::common::junction(&h.root().join("subalias"), &h.root().join("sub"));
    assert_eq!(
        h.code("list_boards", json!({"under": "outdir"})).await,
        "not_found"
    );
    let (paths, _) = listed(&h, json!({"under": "subalias"})).await;
    assert_eq!(paths, ["sub/deep.board"]);
}
