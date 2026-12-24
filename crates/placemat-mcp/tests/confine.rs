//! Path confinement, seen through `read_board`: what is refused as malformed, what answers
//! `not_found`, and that nothing outside the root or behind a hidden name is ever read.

use placemat_core::board::{LIMITS, read_file_stamped};
use serde_json::json;

#[cfg(unix)]
use crate::common::HANG;
use crate::common::{BOX, Harness};

async fn fixture() -> Harness {
    Harness::start(&[
        ("a.board", BOX),
        ("UP.BOARD", BOX),
        ("sub/deep.board", BOX),
        ("dir.board/in.board", BOX),
        ("notes.txt", "x"),
        (".git/x.board", BOX),
        (".hidden.board", BOX),
        ("sub/.h/x.board", BOX),
    ])
    .await
}

async fn code(h: &Harness, path: &str) -> String {
    h.code("read_board", json!({"path": path})).await
}

#[tokio::test]
async fn a_board_under_the_root_is_read_by_its_relative_path() {
    let h = fixture().await;
    for path in [
        "a.board",
        "UP.BOARD",
        "sub/deep.board",
        "dir.board/in.board",
    ] {
        let body = h.ok("read_board", json!({"path": path})).await;
        assert_eq!(body["path"], path);
    }
}

#[tokio::test]
async fn a_malformed_path_is_invalid_whether_or_not_it_names_a_file() {
    let h = fixture().await;
    let rows = [
        "",
        "/a.board",
        "/etc/passwd",
        "a\\b.board",
        "sub\\deep.board",
        "a\0.board",
        "sub//deep.board",
        "a.board/",
        "./a.board",
        "sub/./deep.board",
        "../a.board",
        "sub/../a.board",
        "..",
        ".git/x.board",
        ".hidden.board",
        "sub/.h/x.board",
        "C:a.board",
        "C:/a.board",
        "a.board:stream",
        "sub./deep.board",
        "sub /deep.board",
        "a.board.",
        "a.board ",
        "notes.txt",
        "a",
        "sub",
        "a.boar",
        "a.board.txt",
    ];
    for path in rows {
        assert_eq!(code(&h, path).await, "invalid_path", "{path:?}");
    }
}

#[tokio::test]
async fn every_windows_device_name_is_invalid_on_every_platform() {
    let h = fixture().await;
    let mut names: Vec<String> = ["CON", "PRN", "AUX", "NUL"].map(String::from).to_vec();
    for port in ["COM", "LPT"] {
        names.extend((1..=9).map(|n| format!("{port}{n}")));
        names.extend(['¹', '²', '³'].map(|n| format!("{port}{n}")));
    }
    for name in names {
        let lower = name.to_lowercase();
        let rows = [
            format!("{name}.board"),
            format!("{lower}.board"),
            format!("{name}/a.board"),
            format!("sub/{lower}/a.board"),
            format!("sub/{name}.x.board"),
        ];
        for path in rows {
            assert_eq!(code(&h, &path).await, "invalid_path", "{path:?}");
        }
    }
}

#[tokio::test]
async fn what_is_not_a_board_file_under_the_root_is_not_found() {
    let h = fixture().await;
    for path in [
        "nope.board",
        "sub/nope.board",
        "nodir/a.board",
        "dir.board",
        "a.board/x.board",
    ] {
        assert_eq!(code(&h, path).await, "not_found", "{path:?}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_link_cannot_leave_the_root_or_reach_what_the_rules_hide() {
    use std::os::unix::fs::symlink;
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("b.board"), BOX).unwrap();
    let h = fixture().await;
    let root = h.root().to_path_buf();
    symlink(outside.path().join("b.board"), root.join("out.board")).unwrap();
    symlink(outside.path(), root.join("outdir")).unwrap();
    symlink(root.join(".git/x.board"), root.join("tohidden.board")).unwrap();
    symlink(root.join("notes.txt"), root.join("totxt.board")).unwrap();
    symlink(root.join("loop.board"), root.join("loop.board")).unwrap();
    symlink(root.join("a.board"), root.join("alias.board")).unwrap();
    symlink(root.join("sub"), root.join("subalias")).unwrap();
    for path in [
        "out.board",
        "outdir/b.board",
        "tohidden.board",
        "totxt.board",
        "loop.board",
    ] {
        assert_eq!(code(&h, path).await, "not_found", "{path:?}");
    }
    // A link that stays inside reads the file it names, under that file's own path.
    for (path, real) in [
        ("alias.board", "a.board"),
        ("subalias/deep.board", "sub/deep.board"),
    ] {
        let body = h.ok("read_board", json!({"path": path})).await;
        assert_eq!(body["path"], real, "{path:?}");
    }
}

// Two workers: were the open to block, the server's thread hangs and the timeout still fires.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fifo_named_like_a_board_answers_without_hanging() {
    let h = fixture().await;
    let made = std::process::Command::new("mkfifo")
        .arg(h.root().join("pipe.board"))
        .status()
        .unwrap();
    assert!(made.success(), "mkfifo failed");
    let answered =
        tokio::time::timeout(std::time::Duration::from_secs(10), code(&h, "pipe.board")).await;
    assert_eq!(answered.expect("read_board hung on a FIFO"), "not_found");
}

#[tokio::test]
async fn a_file_over_the_cap_is_too_large() {
    let h = fixture().await;
    std::fs::write(
        h.root().join("big.board"),
        vec![b'\n'; LIMITS.hard_bytes + 1],
    )
    .unwrap();
    assert_eq!(code(&h, "big.board").await, "too_large");
}

#[tokio::test]
async fn the_revision_is_the_disk_stamps() {
    let h = fixture().await;
    let path = h.root().join("a.board");
    let first = h.ok("read_board", json!({"path": "a.board"})).await;
    let revision = first["revision"].as_str().unwrap();
    assert_eq!(revision.len(), 16, "{revision}");
    assert!(
        revision
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
        "{revision}"
    );
    assert_eq!(revision, read_file_stamped(&path).unwrap().1.revision());
    // Other bytes, another revision.
    std::fs::write(&path, BOX.replace("size 200 100", "size 201 100")).unwrap();
    let second = h.ok("read_board", json!({"path": "a.board"})).await;
    assert_ne!(second["revision"], first["revision"]);
    assert_eq!(
        second["revision"],
        read_file_stamped(&path).unwrap().1.revision()
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_socket_named_like_a_board_is_not_found() {
    let h = fixture().await;
    let _socket = std::os::unix::net::UnixListener::bind(h.root().join("s.board")).unwrap();
    assert_eq!(code(&h, "s.board").await, "not_found");
}

/// Asks `edit_board` to change the node `name`, which is no file: it must be `not_found`, as for
/// `read_board`, with the node as it was and nothing left beside it.
#[cfg(unix)]
async fn assert_an_edit_refuses_the_node(h: &Harness, name: &str) {
    use std::os::unix::fs::MetadataExt as _;
    let node = h.root().join(name);
    let look = || {
        let stat = std::fs::symlink_metadata(&node).unwrap();
        let mut names: Vec<_> = std::fs::read_dir(h.root())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        names.sort();
        // The mode holds the node's type too.
        (stat.ino(), stat.mode(), names)
    };
    let before = look();
    let ops = json!([{"op": "add", "kind": "rect", "x": 0, "y": 0}]);
    let call = h.code("edit_board", json!({"path": name, "ops": ops}));
    let answered = tokio::time::timeout(HANG, call).await;
    // Opening a FIFO for both ends frees a worker stuck on it, so a hang fails and does not stay.
    let _freed = std::fs::File::options().read(true).write(true).open(&node);
    assert_eq!(answered.expect("edit_board hung"), "not_found");
    assert_eq!(look(), before);
}

// Two workers, as for `read_board` on a FIFO.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_edit_of_a_fifo_named_like_a_board_is_refused_without_hanging() {
    let h = fixture().await;
    let made = std::process::Command::new("mkfifo")
        .arg(h.root().join("pipe.board"))
        .status()
        .unwrap();
    assert!(made.success(), "mkfifo failed");
    assert_an_edit_refuses_the_node(&h, "pipe.board").await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_edit_of_a_socket_named_like_a_board_is_refused_without_hanging() {
    let h = fixture().await;
    let _socket = std::os::unix::net::UnixListener::bind(h.root().join("s.board")).unwrap();
    assert_an_edit_refuses_the_node(&h, "s.board").await;
}

/// What both tools answer, `list_boards` with and without a folder.
async fn all_codes(h: &Harness) -> [String; 3] {
    [
        code(h, "a.board").await,
        h.code("list_boards", json!({})).await,
        h.code("list_boards", json!({"under": "sub"})).await,
    ]
}

#[tokio::test]
async fn a_deleted_root_is_unavailable_to_both_tools() {
    let h = fixture().await;
    std::fs::remove_dir_all(h.root()).unwrap();
    assert_eq!(all_codes(&h).await, ["root_unavailable"; 3]);
}

#[cfg(unix)]
#[tokio::test]
async fn a_root_replaced_by_a_link_or_another_folder_is_unavailable_until_it_is_back() {
    let h = fixture().await;
    let away = tempfile::tempdir().unwrap();
    let kept = away.path().join("kept");
    let other = away.path().join("other");
    std::fs::create_dir_all(other.join("sub")).unwrap();
    std::fs::write(other.join("a.board"), BOX).unwrap();
    std::fs::rename(h.root(), &kept).unwrap();
    std::os::unix::fs::symlink(&other, h.root()).unwrap();
    assert_eq!(all_codes(&h).await, ["root_unavailable"; 3], "a link");
    std::fs::remove_file(h.root()).unwrap();
    std::fs::rename(&other, h.root()).unwrap();
    assert_eq!(all_codes(&h).await, ["root_unavailable"; 3], "a folder");
    // The root is opened on every call, so the served folder is found again once it returns.
    std::fs::rename(h.root(), &other).unwrap();
    std::fs::rename(&kept, h.root()).unwrap();
    let body = h.ok("read_board", json!({"path": "a.board"})).await;
    assert_eq!(body["path"], "a.board");
}

/// The 8.3 alias `dir /x` shows for the entry `long` of `folder`, if it has one.
#[cfg(windows)]
fn short_name(folder: &std::path::Path, long: &str) -> Option<String> {
    let plain = folder.to_string_lossy();
    let plain = plain.strip_prefix(r"\\?\").unwrap_or(&plain);
    let out = std::process::Command::new("cmd")
        .args(["/c", "dir", "/x", "/a", plain])
        .output()
        .unwrap();
    let listing = String::from_utf8_lossy(&out.stdout);
    // A row ends with the alias, when there is one, then the long name.
    let alias = listing
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>())
        .find(|words| words.last() == Some(&long))
        .and_then(|words| words.len().checked_sub(2).map(|i| words[i].to_owned()))
        .filter(|word| word.contains('~'));
    if alias.is_none() {
        eprintln!("no 8.3 alias for {long:?} in:\n{listing}");
    }
    alias
}

#[cfg(windows)]
#[tokio::test]
async fn a_path_in_another_case_answers_the_path_on_disk() {
    let h = Harness::start(&[("sub/x.board", BOX)]).await;
    let body = h.ok("read_board", json!({"path": "SUB/X.BOARD"})).await;
    assert_eq!(body["path"], "sub/x.board");
}

// Only a file's alias was measured on the runner (probe 6), so that half must run; a folder's
// and a dot folder's are checked where the volume made one, and skipped with a line otherwise.
#[cfg(windows)]
#[tokio::test]
async fn a_short_name_answers_the_long_path_and_cannot_reach_a_dot_folder() {
    let h = Harness::start(&[
        ("averylongfilename.board", BOX),
        ("averylongfoldername/x.board", BOX),
        (".hidden/x.board", BOX),
    ])
    .await;
    // An alias keeps three letters of the extension, so it never passes the board form.
    let file = short_name(h.root(), "averylongfilename.board").expect("no alias for the file");
    assert_eq!(code(&h, &file).await, "invalid_path", "{file}");
    match short_name(h.root(), "averylongfoldername") {
        Some(long) => {
            let body = h
                .ok("read_board", json!({"path": format!("{long}/x.board")}))
                .await;
            assert_eq!(body["path"], "averylongfoldername/x.board", "{long}");
        }
        None => eprintln!("SKIPPED: the folder's alias half"),
    }
    match short_name(h.root(), ".hidden") {
        Some(hidden) => assert_eq!(
            code(&h, &format!("{hidden}/x.board")).await,
            "not_found",
            "{hidden}"
        ),
        None => eprintln!("SKIPPED: the dot folder's alias half"),
    }
}

#[cfg(windows)]
#[tokio::test]
async fn a_link_cannot_leave_the_root_or_reach_what_the_rules_hide_on_windows() {
    use std::os::windows::fs::{symlink_dir, symlink_file};
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("b.board"), BOX).unwrap();
    let h = fixture().await;
    let root = h.root().to_path_buf();
    symlink_file(outside.path().join("b.board"), root.join("out.board")).unwrap();
    crate::common::junction(&root.join("outdir"), outside.path());
    symlink_dir(outside.path(), root.join("outlink")).unwrap();
    let target = crate::common::plain(&root);
    symlink_file(target.join(".git/x.board"), root.join("tohidden.board")).unwrap();
    symlink_file(target.join("notes.txt"), root.join("totxt.board")).unwrap();
    symlink_file(target.join("a.board"), root.join("alias.board")).unwrap();
    crate::common::junction(&root.join("subalias"), &root.join("sub"));
    for path in [
        "out.board",
        "outdir/b.board",
        "outlink/b.board",
        "tohidden.board",
        "totxt.board",
    ] {
        assert_eq!(code(&h, path).await, "not_found", "{path:?}");
    }
    // A link that stays inside reads the file it names, under that file's own path.
    for (path, real) in [
        ("alias.board", "a.board"),
        ("subalias/deep.board", "sub/deep.board"),
    ] {
        let body = h.ok("read_board", json!({"path": path})).await;
        assert_eq!(body["path"], real, "{path:?}");
    }
}

#[cfg(windows)]
#[tokio::test]
async fn a_root_replaced_by_a_junction_or_another_folder_is_unavailable_until_it_is_back() {
    let h = fixture().await;
    let away = tempfile::tempdir().unwrap();
    let kept = away.path().join("kept");
    let other = away.path().join("other");
    std::fs::create_dir_all(other.join("sub")).unwrap();
    std::fs::write(other.join("a.board"), BOX).unwrap();
    std::fs::rename(h.root(), &kept).unwrap();
    crate::common::junction(h.root(), &other);
    assert_eq!(all_codes(&h).await, ["root_unavailable"; 3], "a junction");
    std::fs::remove_dir(h.root()).unwrap();
    std::fs::rename(&other, h.root()).unwrap();
    assert_eq!(all_codes(&h).await, ["root_unavailable"; 3], "a folder");
    // The root is opened on every call, so the served folder is found again once it returns.
    std::fs::rename(h.root(), &other).unwrap();
    std::fs::rename(&kept, h.root()).unwrap();
    let body = h.ok("read_board", json!({"path": "a.board"})).await;
    assert_eq!(body["path"], "a.board");
}
