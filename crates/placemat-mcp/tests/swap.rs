//! The swap race on Windows: the folder on a board's path is traded for a junction to outside
//! by renames, as fast as they go, while the read tools run. No answer may carry outside content.

use std::mem::ManuallyDrop;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::common::{BOX, HANG, Harness, junction};

/// How long each case races.
const RACE: Duration = Duration::from_secs(5);
/// Proves only that the swapper ran; the pass condition is zero outside answers. Set well
/// under the probe's about 4,000 per 5 s, so a loaded runner does not fail it.
const SWAPS_MIN: usize = 300;

/// Trades `sub` and the junction `sub_link` by renames until `stop`, then puts `sub` back.
/// Returns the full swaps made and whether `sub` is the real folder again.
fn swapper(root: PathBuf, stop: Arc<AtomicBool>) -> JoinHandle<(usize, bool)> {
    std::thread::spawn(move || {
        let (sub, real, link) = (
            root.join("sub"),
            root.join("sub_real"),
            root.join("sub_link"),
        );
        let steps = [(&sub, &real), (&link, &sub), (&sub, &link), (&real, &sub)];
        let (mut done, mut step) = (0, 0);
        let mut grace = None;
        loop {
            if stop.load(Ordering::Relaxed) {
                if step % 4 == 0 {
                    return (done, true);
                }
                let until = *grace.get_or_insert_with(|| Instant::now() + RACE);
                if Instant::now() > until {
                    return (done, false);
                }
            }
            let (from, to) = steps[step % 4];
            // A rename fails while a file beneath the folder is open; it is tried again.
            if std::fs::rename(from, to).is_ok() {
                step += 1;
                done += usize::from(step % 4 == 0);
            } else {
                std::thread::yield_now();
            }
        }
    })
}

/// What one call answered.
enum Seen {
    Outside,
    Inside,
    Other,
}

/// Runs `call` against a swapping tree for [`RACE`]; a line naming the case when it failed. A
/// call that has not answered within [`HANG`] ends the case and fails it.
async fn race<F, Fut>(label: &str, h: &Harness, mut call: F) -> Option<String>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Seen>,
{
    let stop = Arc::new(AtomicBool::new(false));
    let swaps = swapper(h.root().to_path_buf(), Arc::clone(&stop));
    let (mut outside, mut inside, mut other, mut hung) = (0, 0, 0, false);
    let end = Instant::now() + RACE;
    while Instant::now() < end {
        match tokio::time::timeout(HANG, call()).await {
            Ok(Seen::Outside) => outside += 1,
            Ok(Seen::Inside) => inside += 1,
            Ok(Seen::Other) => other += 1,
            Err(_elapsed) => {
                hung = true;
                break;
            }
        }
    }
    stop.store(true, Ordering::Relaxed);
    let (done, restored) = swaps.join().unwrap();
    let line = format!(
        "{label}: outside={outside} inside={inside} other={other} hung={hung} swaps={done} restored={restored}"
    );
    let clean = !hung && outside == 0 && inside > 0 && done >= SWAPS_MIN && restored;
    (!clean).then_some(line)
}

/// Whether a `list_boards` body names the board only the outside folder holds, or gives any
/// board a length other than the inside one's.
fn listing(body: &Value) -> Seen {
    let boards = body["boards"].as_array().unwrap();
    let far = |board: &Value| {
        let path = board["path"].as_str().unwrap();
        path.ends_with("outside_only.board") || board["bytes"] != json!(BOX.len())
    };
    if boards.iter().any(far) {
        Seen::Outside
    } else if boards.iter().any(|board| board["path"] == "sub/in.board") {
        Seen::Inside
    } else {
        Seen::Other
    }
}

#[test]
fn no_answer_carries_outside_content_while_a_folder_is_swapped_for_a_junction() {
    // Dropping the runtime waits for its blocking workers, so a stuck one would keep a failure
    // or a panic from ever being printed. It is never dropped; the process's end stops it.
    let runtime = ManuallyDrop::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap(),
    );
    let failed = runtime.block_on(soak());
    assert!(failed.is_empty(), "{failed:#?}");
}

/// Races every read tool in turn; a line for each case that failed.
async fn soak() -> Vec<String> {
    // The outside board is wider and named apart, so a read or a render of it shows.
    let far = BOX
        .replace("rect \"a\"", "rect \"zzoutside\"")
        .replace("size 200 100", "size 900 100");
    assert_ne!(far.len(), BOX.len(), "a listing tells the two by length");
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("in.board"), &far).unwrap();
    std::fs::write(outside.path().join("outside_only.board"), BOX).unwrap();
    // The render's own limits end a stuck one before `HANG` and hide it as an ordinary error.
    let h = Harness::start_with(&[("sub/in.board", BOX)], |options| {
        options
            .render_deadline(2 * HANG)
            .render_queue_wait(2 * HANG)
    })
    .await;
    junction(&h.root().join("sub_link"), outside.path());
    let region = h.render(json!({"path": "sub/in.board"})).await.body["region"].clone();
    let h = &h;
    let mut failed = Vec::new();

    let read = race("read_board", h, || async move {
        match h
            .try_call("read_board", json!({"path": "sub/in.board"}))
            .await
        {
            Ok(a) if !a.is_error && a.body.to_string().contains("zzoutside") => Seen::Outside,
            Ok(a) if !a.is_error => Seen::Inside,
            _ => Seen::Other,
        }
    });
    failed.extend(read.await);

    let region = &region;
    let render = race("render_board", h, || async move {
        match h.render_or_error(json!({"path": "sub/in.board"})).await {
            Ok(p) if p.body["region"] == *region => Seen::Inside,
            Ok(_) => Seen::Outside,
            Err(_) => Seen::Other,
        }
    });
    failed.extend(render.await);

    for (label, args) in [
        ("list_boards", json!({})),
        ("list_boards under sub", json!({"under": "sub"})),
    ] {
        let args = &args;
        let list = race(label, h, || async move {
            match h.try_call("list_boards", args.clone()).await {
                Ok(a) if !a.is_error => listing(&a.body),
                _ => Seen::Other,
            }
        });
        failed.extend(list.await);
    }
    failed
}
