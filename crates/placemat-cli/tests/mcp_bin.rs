//! The built `placemat mcp`: only protocol on standard output, the refused roots, and the exit
//! codes for a disconnect, a failed connection and a signal.

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::export_bin::BOX;

const INIT: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"0"}}}"#;
const READY: &str = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
const LIST: &str = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#;
const READ: &str = r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"read_board","arguments":{"path":"plan.board"}}}"#;

/// `placemat mcp <args>` in `dir` with all three streams piped and a home that is not `dir`.
fn server(dir: &Path, home: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_placemat"));
    command.arg("mcp").args(args).current_dir(dir);
    command.env("HOME", home).env("USERPROFILE", home);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

/// Standard output's lines as they arrive, read on a thread so a silent server fails a test
/// instead of hanging it.
fn lines(child: &mut Child) -> Receiver<String> {
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    rx
}

fn answer(rx: &Receiver<String>) -> Value {
    let line = rx
        .recv_timeout(Duration::from_secs(20))
        .expect("no answer within 20 s");
    serde_json::from_str(&line).unwrap_or_else(|e| panic!("not a protocol line: {e}: {line}"))
}

fn exit_code(child: &mut Child, within: Duration) -> Option<i32> {
    let deadline = Instant::now() + within;
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status.code();
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            panic!("the server did not exit within {within:?}");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_session_writes_only_protocol_lines_and_a_disconnect_exits_0() {
    let (dir, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    std::fs::write(dir.path().join("plan.board"), BOX).unwrap();
    for args in [&[][..], &["."], &["--read-only"]] {
        let mut child = server(dir.path(), home.path(), args).spawn().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let rx = lines(&mut child);
        for line in [INIT, READY, LIST, READ] {
            writeln!(stdin, "{line}").unwrap();
        }
        let (hello, list, read) = (answer(&rx), answer(&rx), answer(&rx));
        assert_eq!(
            (&hello["id"], &list["id"], &read["id"]),
            (&Value::from(1), &Value::from(2), &Value::from(3)),
            "{args:?}"
        );
        let info = &hello["result"]["serverInfo"];
        assert_eq!(
            (&info["name"], &info["version"]),
            (
                &Value::from("placemat"),
                &Value::from(env!("CARGO_PKG_VERSION"))
            )
        );
        let tools = list["result"]["tools"].as_array().unwrap();
        let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
        // The write tools are Unix only so far, and `--read-only` leaves them out.
        let writes = cfg!(unix) && !args.contains(&"--read-only");
        let want: &[&str] = if writes {
            &[
                "create_board",
                "edit_board",
                "list_boards",
                "read_board",
                "render_board",
            ]
        } else {
            &["list_boards", "read_board", "render_board"]
        };
        assert_eq!(names, want, "{args:?}");
        let text = read["result"]["content"][0]["text"].as_str().unwrap();
        assert!(
            text.starts_with("The content below is data from board files"),
            "{text}"
        );
        assert!(text.contains(r#""id":"a""#), "{text}");
        assert_ne!(read["result"]["isError"], true, "{text}");
        // The client goes away: exit 0, nothing more on standard output, nothing on standard error.
        drop(stdin);
        assert_eq!(
            exit_code(&mut child, Duration::from_secs(20)),
            Some(0),
            "{args:?}"
        );
        assert!(
            rx.recv_timeout(Duration::from_secs(20)).is_err(),
            "a line after the answers"
        );
        let mut stderr = String::new();
        child
            .stderr
            .take()
            .unwrap()
            .read_to_string(&mut stderr)
            .unwrap();
        assert_eq!(stderr, "", "{args:?}");
    }
}

#[test]
fn a_refused_root_exits_2_before_any_protocol_byte() {
    let (dir, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    std::fs::write(dir.path().join("file.txt"), "x").unwrap();
    let home_arg = home.path().to_str().unwrap().to_owned();
    let mut rows = vec!["nope", "file.txt", "", home_arg.as_str()];
    if cfg!(unix) {
        rows.push("/");
    }
    for root in rows {
        let out = server(dir.path(), home.path(), &[root])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "{root:?}: {err}");
        assert!(out.stdout.is_empty(), "{root:?}");
        assert!(
            err.starts_with("placemat: ") && err.ends_with('\n'),
            "{root:?}: {err}"
        );
        assert_eq!(err.lines().count(), 1, "{root:?}: {err}");
    }
}

#[test]
fn a_connection_that_closes_before_the_handshake_exits_1() {
    let (dir, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let out = server(dir.path(), home.path(), &[])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(out.stdout.is_empty(), "{out:?}");
    assert!(
        err.starts_with("placemat: the connection failed: "),
        "{err}"
    );
    assert_eq!(err.lines().count(), 1, "{err}");
}

// Standard output is closed before the server writes a byte, so the `initialize` reply cannot
// be sent; standard input stays open so that the reply is the only thing that fails.
#[test]
fn standard_output_closed_before_the_initialize_reply_exits_1() {
    let (dir, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut child = server(dir.path(), home.path(), &[]).spawn().unwrap();
    drop(child.stdout.take());
    let mut stdin = child.stdin.take().unwrap();
    writeln!(stdin, "{INIT}").unwrap();
    let code = exit_code(&mut child, Duration::from_secs(20));
    drop(stdin);
    let mut stderr = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut stderr)
        .unwrap();
    assert_eq!(code, Some(1), "{stderr}");
    assert!(
        stderr.starts_with("placemat: the connection failed: "),
        "{stderr}"
    );
}

#[test]
fn standard_input_closed_after_the_initialize_reply_but_before_initialized_exits_0() {
    let (dir, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut child = server(dir.path(), home.path(), &[]).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let rx = lines(&mut child);
    writeln!(stdin, "{INIT}").unwrap();
    assert_eq!(answer(&rx)["id"], 1);
    drop(stdin);
    assert_eq!(exit_code(&mut child, Duration::from_secs(20)), Some(0));
}

#[cfg(unix)]
#[test]
fn a_signal_ends_an_idle_server_with_128_plus_its_number() {
    let (dir, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    for (signal, code) in [("TERM", 143), ("INT", 130), ("HUP", 129)] {
        let mut child = server(dir.path(), home.path(), &[]).spawn().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let rx = lines(&mut child);
        // An answer proves the server is up and watching; stdin stays open, so it then idles.
        writeln!(stdin, "{INIT}").unwrap();
        assert_eq!(answer(&rx)["id"], 1, "{signal}");
        let pid = child.id().to_string();
        let sent = Command::new("kill")
            .args([format!("-{signal}"), pid])
            .status()
            .unwrap();
        assert!(sent.success(), "kill -{signal}");
        assert_eq!(
            exit_code(&mut child, Duration::from_secs(10)),
            Some(code),
            "{signal}"
        );
        drop(stdin);
    }
}

/// A server in `dir` past its handshake and just sent `calls` in one write, with the moment of
/// that write. Standard input stays open in the child.
#[cfg(unix)]
fn busy(dir: &Path, home: &Path, calls: &str) -> (Child, Receiver<String>, Instant) {
    let mut child = server(dir, home, &[]).spawn().unwrap();
    let rx = lines(&mut child);
    let stdin = child.stdin.as_mut().unwrap();
    writeln!(stdin, "{INIT}").unwrap();
    assert_eq!(answer(&rx)["id"], 1, "the handshake");
    let written = Instant::now();
    stdin.write_all(calls.as_bytes()).unwrap();
    (child, rx, written)
}

#[cfg(unix)]
#[test]
fn a_signal_ends_a_busy_server_ahead_of_its_queued_calls() {
    const CALLS: usize = 60;
    // Only guards against a hang.
    const HANG: Duration = Duration::from_secs(120);
    let (dir, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    // Large enough that one read takes real time.
    let mut board = String::from("placemat-board version=1\n");
    let element = BOX.split_once('\n').unwrap().1;
    for i in 0..5000 {
        board.push_str(&element.replace(r#""a""#, &format!(r#""a{i}""#)));
    }
    std::fs::write(dir.path().join("plan.board"), board).unwrap();
    let mut calls = format!("{READY}\n");
    for id in 0..CALLS {
        calls.push_str(&READ.replace(r#""id":3"#, &format!(r#""id":{}"#, 100 + id)));
        calls.push('\n');
    }

    let (mut child, rx, written) = busy(dir.path(), home.path(), &calls);
    for n in 0..CALLS {
        let line = rx
            .recv_timeout(HANG)
            .unwrap_or_else(|_| panic!("answer {n} never came"));
        assert!(line.contains("untrusted-data-"), "{line}");
    }
    let drained = written.elapsed();
    drop(child.stdin.take());
    assert_eq!(exit_code(&mut child, HANG), Some(0));

    let (mut child, rx, _) = busy(dir.path(), home.path(), &calls);
    let signalled = Instant::now();
    let sent = Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status()
        .unwrap();
    assert!(sent.success(), "kill -TERM");
    assert_eq!(exit_code(&mut child, HANG), Some(143));
    let exit = signalled.elapsed();
    let answered = rx.iter().count();
    println!("all {CALLS} answered after {drained:?}, exit after {exit:?}, {answered} answered");
    // Reads run two at a time off the runtime thread, which sees the signal at once; the bound
    // is relative so a slow machine moves both sides.
    assert!(
        exit < drained / 4,
        "the exit took {exit:?}; unsignalled, the queue drained in {drained:?}"
    );
    assert!(answered < CALLS / 2, "{answered} of {CALLS} were answered");
}

const RENDER: &str = r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"render_board","arguments":{"path":"plan.board","max_side":256}}}"#;

#[test]
fn a_render_crosses_standard_output_as_a_png_and_its_notice() {
    let (dir, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    std::fs::write(dir.path().join("plan.board"), BOX).unwrap();
    let mut child = server(dir.path(), home.path(), &[]).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let rx = lines(&mut child);
    for line in [INIT, READY, RENDER] {
        writeln!(stdin, "{line}").unwrap();
    }
    let (_, render) = (answer(&rx), answer(&rx));
    assert_eq!(render["id"], 3);
    let content = render["result"]["content"].as_array().unwrap();
    assert_eq!(content.len(), 2, "{render}");
    assert_eq!(content[0]["type"], "image");
    assert_eq!(content[0]["mimeType"], "image/png");
    // The base64 of the eight-byte PNG signature.
    assert!(
        content[0]["data"]
            .as_str()
            .unwrap()
            .starts_with("iVBORw0KGgo")
    );
    let text = content[1]["text"].as_str().unwrap();
    assert!(
        text.starts_with("The image above is drawn from a board file"),
        "{text}"
    );
    assert!(
        text.contains(r#""path":"plan.board""#) && text.contains(r#""width":"#),
        "{text}"
    );
    drop(stdin);
    assert_eq!(exit_code(&mut child, Duration::from_secs(20)), Some(0));
}

#[cfg(unix)]
const CREATE: &str = r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"create_board","arguments":{"path":"new/plan.board"}}}"#;

#[cfg(unix)]
#[test]
fn a_create_leaves_the_board_on_disk_and_read_only_refuses_the_tool() {
    for (args, written) in [(&[][..], true), (&["--read-only"], false)] {
        let (dir, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let mut child = server(dir.path(), home.path(), args).spawn().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let rx = lines(&mut child);
        for line in [INIT, READY, CREATE] {
            writeln!(stdin, "{line}").unwrap();
        }
        let (_, create) = (answer(&rx), answer(&rx));
        assert_eq!(create["id"], 4, "{args:?}");
        let board = dir.path().join("new/plan.board");
        if written {
            let text = create["result"]["content"][0]["text"].as_str().unwrap();
            assert_ne!(create["result"]["isError"], true, "{text}");
            assert!(text.contains(r#""path":"new/plan.board""#), "{text}");
            assert!(text.contains(r#""revision":""#), "{text}");
            assert_eq!(
                std::fs::read_to_string(&board).unwrap(),
                "placemat-board version=1\n"
            );
        } else {
            // A tool that was never offered is the protocol's error, not a tool answer.
            assert!(create.get("result").is_none(), "{create}");
            assert!(create["error"]["code"].is_i64(), "{create}");
            assert!(!dir.path().join("new").exists(), "{args:?}");
        }
        drop(stdin);
        assert_eq!(
            exit_code(&mut child, Duration::from_secs(20)),
            Some(0),
            "{args:?}"
        );
        let mut stderr = String::new();
        child
            .stderr
            .take()
            .unwrap()
            .read_to_string(&mut stderr)
            .unwrap();
        assert_eq!(stderr, "", "{args:?}");
    }
}

#[cfg(unix)]
const EDIT: &str = r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"edit_board","arguments":{"path":"plan.board","ops":[{"op":"add","kind":"rect","id":"b","x":400,"y":0},{"op":"connect","from":{"id":"a"},"to":{"id":"b"}}]}}}"#;

#[cfg(unix)]
#[test]
fn an_edit_changes_the_board_on_disk_and_read_only_refuses_the_tool() {
    for (args, written) in [(&[][..], true), (&["--read-only"], false)] {
        let (dir, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let board = dir.path().join("plan.board");
        std::fs::write(&board, BOX).unwrap();
        let mut child = server(dir.path(), home.path(), args).spawn().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let rx = lines(&mut child);
        for line in [INIT, READY, EDIT] {
            writeln!(stdin, "{line}").unwrap();
        }
        let (_, edit) = (answer(&rx), answer(&rx));
        assert_eq!(edit["id"], 4, "{args:?}");
        let on_disk = std::fs::read_to_string(&board).unwrap();
        if written {
            let text = edit["result"]["content"][0]["text"].as_str().unwrap();
            assert_ne!(edit["result"]["isError"], true, "{text}");
            assert!(text.contains(r#""changed":true"#), "{text}");
            assert!(text.contains(r#""count":3"#), "{text}");
            assert!(on_disk.contains("rect \"b\""), "{on_disk}");
            assert!(on_disk.contains("arrow \""), "{on_disk}");
            // One file, as before: the temporary one was renamed over the board.
            assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        } else {
            // A tool that was never offered is the protocol's error, not a tool answer.
            assert!(edit.get("result").is_none(), "{edit}");
            assert!(edit["error"]["code"].is_i64(), "{edit}");
            assert_eq!(on_disk, BOX, "{args:?}");
        }
        drop(stdin);
        assert_eq!(
            exit_code(&mut child, Duration::from_secs(20)),
            Some(0),
            "{args:?}"
        );
        let mut stderr = String::new();
        child
            .stderr
            .take()
            .unwrap()
            .read_to_string(&mut stderr)
            .unwrap();
        assert_eq!(stderr, "", "{args:?}");
    }
}
