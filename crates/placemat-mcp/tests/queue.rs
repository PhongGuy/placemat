//! One render at a time: a render past its deadline, a busy queue, and a cancel, through an
//! in-process client. A gated stop hook stands in for one long element, so nothing races a sleep.

use std::time::Duration;

use serde_json::{Value, json};

use crate::common::{BOX, Harness, Picture, first_check, gate};

/// Calls until the permit is back: each `busy` waited the full queue wait, so 40 of them mean
/// the stopped worker never gave the permit up.
async fn when_free(h: &Harness, args: &Value) -> Picture {
    for _ in 0..40 {
        match h.render_or_error(args.clone()).await {
            Ok(picture) => return picture,
            Err(error) => assert_eq!(error["code"], "busy", "{error}"),
        }
    }
    panic!("the permit never came back")
}

#[tokio::test]
async fn a_render_past_its_deadline_times_out_and_holds_the_queue_until_its_worker_stops() {
    let (hook, release, mut heard) = gate();
    let h = Harness::start_with(&[("a.board", BOX)], |o| {
        o.render_deadline(Duration::from_secs(3))
            .render_queue_wait(Duration::from_millis(500))
            .render_stop_hook(hook)
    })
    .await;
    let args = json!({"path": "a.board", "max_side": 256});
    assert_eq!(h.code("render_board", args.clone()).await, "timed_out");
    first_check(&mut heard).await;
    assert_eq!(h.code("render_board", args.clone()).await, "busy");
    drop(release);
    assert_eq!(when_free(&h, &args).await.body["drawn"], 1);
}

#[tokio::test]
async fn a_cancelled_render_holds_the_queue_only_until_its_worker_stops() {
    let (hook, release, mut heard) = gate();
    let h = Harness::start_with(&[("a.board", BOX)], |o| {
        o.render_queue_wait(Duration::from_millis(500))
            .render_stop_hook(hook)
    })
    .await;
    let args = json!({"path": "a.board", "max_side": 256});
    let handle = h.start_call("render_board", args.clone()).await;
    first_check(&mut heard).await;
    handle.cancel(None).await.unwrap();
    assert_eq!(h.code("render_board", args.clone()).await, "busy");
    drop(release);
    assert_eq!(when_free(&h, &args).await.body["drawn"], 1);
}

#[tokio::test]
async fn a_queued_call_has_not_read_its_board_when_it_answers_busy() {
    let (hook, release, mut heard) = gate();
    let h = Harness::start_with(&[("a.board", BOX)], |o| {
        o.render_queue_wait(Duration::from_millis(300))
            .render_stop_hook(hook)
    })
    .await;
    let _held = h
        .start_call("render_board", json!({"path": "a.board", "max_side": 256}))
        .await;
    first_check(&mut heard).await;
    // A board that is not there answers not_found once read; busy shows it never was.
    assert_eq!(
        h.code("render_board", json!({"path": "nope.board"})).await,
        "busy"
    );
    drop(release);
}
