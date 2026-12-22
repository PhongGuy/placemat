//! One write at a time through an in-process client: a held step, the queue behind it, a
//! cancel, and an errno injected at a step. The step hook stands in for a slow file system.

use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use placemat_mcp::WriteStep;
use rustix::io::Errno;
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::common::{Harness, first_check, gate};

const EMPTY: &str = "placemat-board version=1\n";

type Hook = Box<dyn Fn(WriteStep) -> Option<i32> + Send + Sync>;

/// A step hook that reports each time `step` is reached, then holds it until the sender is
/// dropped.
fn held_at(step: WriteStep) -> (Hook, Sender<()>, UnboundedReceiver<()>) {
    let (hold, release, heard) = gate();
    let hook: Hook = Box::new(move |at| {
        if at == step {
            hold();
        }
        None
    });
    (hook, release, heard)
}

/// Creates `path` until the slot is free: each `busy` waited the whole queue wait, so 40 of
/// them mean the held worker never gave the slot up.
async fn when_free(h: &Harness, path: &str) -> Value {
    for _ in 0..40 {
        let answer = h.call("create_board", json!({"path": path})).await;
        if !answer.is_error {
            return answer.body;
        }
        assert_eq!(answer.body["error"]["code"], "busy", "{}", answer.text);
    }
    panic!("the write slot never came back")
}

#[tokio::test]
async fn a_held_write_times_out_makes_the_next_busy_and_still_lands() {
    let (hook, release, mut heard) = held_at(WriteStep::Create);
    let h = Harness::start_with(&[], |o| {
        o.write_deadline(Duration::from_millis(500))
            .write_queue_wait(Duration::from_millis(300))
            .write_step_hook(hook)
    })
    .await;
    assert_eq!(
        h.code("create_board", json!({"path": "a.board"})).await,
        "timed_out"
    );
    first_check(&mut heard).await;
    assert!(
        !h.root().join("a.board").exists(),
        "made while its step was held"
    );
    assert_eq!(
        h.code("create_board", json!({"path": "b.board"})).await,
        "busy"
    );
    assert!(!h.root().join("b.board").exists(), "a busy call wrote");
    drop(release);
    when_free(&h, "c.board").await;
    // The worker was past its last stop check, so the first create landed after its answer.
    assert_eq!(
        std::fs::read_to_string(h.root().join("a.board")).unwrap(),
        EMPTY
    );
    assert_eq!(
        h.code("create_board", json!({"path": "a.board"})).await,
        "exists"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_call_cancelled_while_queued_never_writes() {
    let (hook, release, mut heard) = held_at(WriteStep::Create);
    let h = Harness::start_with(&[], |o| o.write_step_hook(hook)).await;
    let _held = h
        .start_call("create_board", json!({"path": "a.board"}))
        .await;
    first_check(&mut heard).await;
    let queued = h
        .start_call("create_board", json!({"path": "b.board"}))
        .await;
    // On this one-thread runtime the server runs each call's task in arrival order, and a
    // call's first poll parks it in the slot's queue; an answer to a later call means b is
    // parked there, so the cancel below lands on a queued call, not one still arriving.
    h.ok("list_boards", json!({})).await;
    queued.cancel(None).await.unwrap();
    drop(release);
    // The slot is handed on in order: had the cancelled call still been queued, it would
    // have written before this one.
    h.ok("create_board", json!({"path": "c.board"})).await;
    assert!(h.root().join("a.board").exists());
    assert!(
        !h.root().join("b.board").exists(),
        "a cancelled queued call wrote"
    );
}

#[tokio::test]
async fn a_cancel_before_the_create_leaves_the_folders_and_no_board() {
    let (hook, release, mut heard) = held_at(WriteStep::WalkMkdir);
    let h = Harness::start_with(&[], |o| o.write_step_hook(hook)).await;
    let call = h
        .start_call("create_board", json!({"path": "made/a.board"}))
        .await;
    first_check(&mut heard).await;
    call.cancel(None).await.unwrap();
    drop(release);
    h.ok("create_board", json!({"path": "c.board"})).await;
    assert!(
        h.root().join("made").is_dir(),
        "the folder made before the stop"
    );
    assert!(
        !h.root().join("made/a.board").exists(),
        "a cancelled call wrote"
    );
}

#[tokio::test]
async fn a_failed_folder_sync_answers_unconfirmed_with_the_board_whole() {
    let h = Harness::start_with(&[], |o| {
        o.write_step_hook(|at| (at == WriteStep::SyncFolder).then(|| Errno::IO.raw_os_error()))
    })
    .await;
    let made = h.ok("create_board", json!({"path": "a/new.board"})).await;
    let keys: Vec<&String> = made.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["path", "revision", "unconfirmed"]);
    assert_eq!(made["unconfirmed"], true);
    let read = h.ok("read_board", json!({"path": "a/new.board"})).await;
    assert_eq!(read["revision"], made["revision"]);
}

#[tokio::test]
async fn a_refused_write_names_its_class_and_is_never_load_failed() {
    let fault = Arc::new(Mutex::new(None::<(WriteStep, Errno)>));
    let hook = {
        let fault = Arc::clone(&fault);
        move |at| {
            let fault = *fault.lock().unwrap();
            fault.and_then(|(step, errno)| (at == step).then(|| errno.raw_os_error()))
        }
    };
    let h = Harness::start_with(&[], |o| o.write_step_hook(hook)).await;
    let failed = |class: &str| json!({"code": "write_failed", "class": class});
    let rows = [
        (WriteStep::WalkOpen, Errno::ACCESS, failed("denied")),
        (WriteStep::WalkMkdir, Errno::ROFS, failed("denied")),
        (
            WriteStep::WalkMkdir,
            Errno::NAMETOOLONG,
            json!({"code": "invalid_path"}),
        ),
        (
            WriteStep::Create,
            Errno::NOENT,
            json!({"code": "not_found"}),
        ),
        (
            WriteStep::Create,
            Errno::NOTDIR,
            json!({"code": "not_found"}),
        ),
        (WriteStep::Create, Errno::DQUOT, failed("no_space")),
        (WriteStep::Write, Errno::NOSPC, failed("no_space")),
        (WriteStep::Write, Errno::IO, failed("io")),
        (WriteStep::SyncFile, Errno::IO, failed("io")),
    ];
    for (n, (step, errno, want)) in rows.into_iter().enumerate() {
        *fault.lock().unwrap() = Some((step, errno));
        let path = format!("d{n}/new.board");
        let error = h.error("create_board", json!({"path": path})).await;
        assert_eq!(error, want, "{step:?} {errno:?}");
        assert!(
            !h.root().join(&path).exists(),
            "{step:?}: the file was left"
        );
        // Folders made before the failure stay.
        let folder_made = !matches!(step, WriteStep::WalkOpen | WriteStep::WalkMkdir);
        assert_eq!(
            h.root().join(format!("d{n}")).is_dir(),
            folder_made,
            "{step:?}"
        );
    }
    *fault.lock().unwrap() = None;
    h.ok("create_board", json!({"path": "d0/new.board"})).await;
}
