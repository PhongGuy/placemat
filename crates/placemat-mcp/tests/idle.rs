//! The release a caller gives the server for when no call is left to serve.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use serde_json::json;

use crate::common::{BOX, Harness};

#[tokio::test]
async fn the_release_given_to_the_options_runs_once_the_server_is_idle() {
    static RELEASED: AtomicUsize = AtomicUsize::new(0);
    let h = Harness::start_with(&[("a.board", BOX)], |options| {
        options.lane_idle(Duration::from_millis(50)).when_idle(|| {
            RELEASED.fetch_add(1, Ordering::SeqCst);
        })
    })
    .await;
    h.ok("read_board", json!({"path": "a.board"})).await;
    let released = async {
        while RELEASED.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(20), released)
        .await
        .expect("the server never ran the release");
    // It is asked for again only after more work.
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(RELEASED.load(Ordering::SeqCst), 1);
}
