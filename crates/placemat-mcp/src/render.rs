//! `render_board`: once the one render permit is free, a blocking worker reads the board and
//! draws it as a PNG, giving up at its deadline or when the call is cancelled, and the call is
//! answered as an image and its notice.

use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use placemat_core::board::Board;
use placemat_core::export::{self, Cap, ExportError, Options, View};
use placemat_core::scene::Rect;
use rmcp::ErrorData;
use rmcp::model::{CallToolResult, ContentBlock};
use serde_json::{Value, json};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

use crate::beneath::OpenRoot;
use crate::error::{ToolError, answer as text_answer};
use crate::fence::{IMAGE_NOTICE, fence};
use crate::read::{open_board, revision};
use crate::shape;

/// The longest side an image has when the caller names none, and the most it may ask for.
pub(crate) const MAX_SIDE: u32 = 1568;
/// The least longest side a caller may ask for; smaller requests are raised to it.
pub(crate) const MAX_SIDE_MIN: u32 = 256;

/// A board read and loaded, with the view to draw of it.
pub(crate) struct Job {
    pub(crate) rel: String,
    pub(crate) revision: String,
    pub(crate) board: Board,
    pub(crate) view: View,
}

/// Opens the board at `path` and frames `region` (the whole board for `None`) at `max_side`,
/// clamped to `MAX_SIDE_MIN..=MAX_SIDE` and `MAX_SIDE` when omitted.
pub(crate) fn prepare(
    root: &OpenRoot<'_>,
    path: &str,
    region: Option<Rect>,
    max_side: Option<u32>,
) -> Result<Job, ToolError> {
    let (rel, bytes, loaded) = open_board(root, path)?;
    let side = max_side.unwrap_or(MAX_SIDE).clamp(MAX_SIDE_MIN, MAX_SIDE);
    Ok(Job {
        rel,
        revision: revision(&bytes),
        board: loaded.board,
        view: View::new(region, side),
    })
}

/// A drawn image and the body that says what it shows.
pub(crate) struct Rendered {
    pub(crate) png: Vec<u8>,
    pub(crate) body: Value,
}

/// Why a draw produced no image.
pub(crate) enum Failed {
    /// `stop` said yes before the image was done.
    Stopped,
    /// A failure the caller is told about.
    Tool(ToolError),
}

/// The most bytes a PNG may have, so its base64 is at most a client's 5,000,000-byte image limit.
pub(crate) const PNG_BYTES_MAX: usize = 3_750_000;

/// Draws `job` on a white background, asking `stop` as the core goes; a PNG longer than
/// `png_bytes_max` is refused.
pub(crate) fn draw(
    job: Job,
    png_bytes_max: usize,
    stop: &dyn Fn() -> bool,
) -> Result<Rendered, Failed> {
    let (png, shown) =
        export::render_view(&job.board, &job.view, &Options::default(), stop).map_err(refused)?;
    if png.len() > png_bytes_max {
        return Err(Failed::Tool(ToolError::TooLarge { cap: "png_bytes" }));
    }
    let body = json!({
        "path": job.rel,
        "revision": job.revision,
        "scale": shown.scale,
        "region": shape::outward(shown.region),
        "width": shown.width,
        "height": shown.height,
        "drawn": shown.drawn,
    });
    Ok(Rendered { png, body })
}

/// Empty is Empty; TooLarge is "detail" or "pixels" by its Cap; Cancelled is Stopped; anything
/// else, which the caller cannot act on, is Internal.
fn refused(error: ExportError) -> Failed {
    let cap = match error {
        ExportError::Cancelled => return Failed::Stopped,
        ExportError::Empty => return Failed::Tool(ToolError::Empty),
        ExportError::TooLarge {
            cap: Cap::Detail, ..
        } => "detail",
        ExportError::TooLarge {
            cap: Cap::Pixels, ..
        } => "pixels",
        // A cap the core adds later, an I/O or a render failure.
        ExportError::TooLarge { .. } | ExportError::Io(_) | ExportError::Render | _ => {
            return Failed::Tool(ToolError::Internal);
        }
    };
    Failed::Tool(ToolError::TooLarge { cap })
}

/// How a render call ended: with an answer for the client, or cancelled by it.
pub(crate) enum Ended {
    Answer(Result<Rendered, ToolError>),
    Cancelled,
}

/// The longest a render may take before the call answers `timed_out`.
pub(crate) const DEADLINE: Duration = Duration::from_secs(10);
/// The longest a call waits for the render slot before it answers `busy`.
pub(crate) const QUEUE_WAIT: Duration = Duration::from_secs(10);

/// A test hook run at every stop check, before the deadline and the cancel are read.
#[derive(Clone)]
pub(crate) struct Hook(pub(crate) Arc<dyn Fn() + Send + Sync>);

impl std::fmt::Debug for Hook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Hook")
    }
}

/// How long a render may run and wait for its turn, and the optional stop-check hook.
#[derive(Clone, Debug)]
pub(crate) struct Limits {
    pub(crate) deadline: Duration,
    pub(crate) queue_wait: Duration,
    pub(crate) hook: Option<Hook>,
    pub(crate) png_bytes_max: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            deadline: DEADLINE,
            queue_wait: QUEUE_WAIT,
            hook: None,
            png_bytes_max: PNG_BYTES_MAX,
        }
    }
}

/// Once the server's one permit is free, runs `prepare` and renders its job on a blocking
/// worker, both within the deadline, unless the client cancels. A queued call holds only
/// `prepare`. The worker stops only between elements, so a render abandoned at its deadline or
/// on a cancel keeps the permit through `prepare` and the outline build, then up to one
/// element's draw.
pub(crate) async fn run(
    prepare: impl FnOnce() -> Result<Job, ToolError> + Send + 'static,
    limits: &Limits,
    permits: Arc<Semaphore>,
    ct: CancellationToken,
) -> Ended {
    let permit = tokio::select! {
        biased;
        () = ct.cancelled() => return Ended::Cancelled,
        waited = tokio::time::timeout(limits.queue_wait, permits.acquire_owned()) => match waited {
            Ok(Ok(permit)) => permit,
            Ok(Err(_closed)) => return Ended::Answer(Err(ToolError::Internal)),
            Err(_elapsed) => return Ended::Answer(Err(ToolError::Busy)),
        },
    };
    let deadline = std::time::Instant::now() + limits.deadline;
    let stop = {
        let (ct, hook) = (ct.clone(), limits.hook.clone());
        move || {
            if let Some(Hook(hook)) = &hook {
                hook();
            }
            ct.is_cancelled() || std::time::Instant::now() >= deadline
        }
    };
    // The worker owns the permit, so the slot stays taken until its thread really stops,
    // even after the call has answered.
    let png_bytes_max = limits.png_bytes_max;
    let worker = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        draw(prepare().map_err(Failed::Tool)?, png_bytes_max, &stop)
    });
    tokio::select! {
        biased;
        () = ct.cancelled() => Ended::Cancelled,
        joined = worker => match joined {
            Ok(Ok(rendered)) => Ended::Answer(Ok(rendered)),
            // The core stops for the deadline and for a cancel alike; the token says which.
            Ok(Err(Failed::Stopped)) if ct.is_cancelled() => Ended::Cancelled,
            Ok(Err(Failed::Stopped)) => Ended::Answer(Err(ToolError::TimedOut)),
            Ok(Err(Failed::Tool(error))) => Ended::Answer(Err(error)),
            Err(_panicked) => Ended::Answer(Err(ToolError::Internal)),
        },
        () = tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)) => {
            Ended::Answer(Err(ToolError::TimedOut))
        }
    }
}

/// A success is the PNG as base64 then one text block: the image notice, a newline and the
/// fenced body. A failure is the usual fenced error; a cancelled call is a protocol error.
pub(crate) fn answer(ended: Ended) -> Result<CallToolResult, ErrorData> {
    match ended {
        Ended::Answer(Ok(Rendered { png, body })) => {
            let data = base64::engine::general_purpose::STANDARD.encode(png);
            let text = format!("{IMAGE_NOTICE}\n{}", fence(&body.to_string()));
            Ok(CallToolResult::success(vec![
                ContentBlock::image(data, "image/png"),
                ContentBlock::text(text),
            ]))
        }
        Ended::Answer(Err(error)) => text_answer(Err(error)),
        Ended::Cancelled => Err(ErrorData::internal_error("the call was cancelled", None)),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex, mpsc};
    use std::time::{Duration, Instant};

    use placemat_core::board::{
        Board, Boxed, Colour, Element, ElementId, Fill, FillStyle, Kind, Point, Seed, Size,
    };
    use placemat_core::export::{Cap, ExportError, View};
    use serde_json::json;
    use tokio::sync::Semaphore;
    use tokio_util::sync::CancellationToken;

    use super::{Ended, Failed, Hook, Job, Limits, PNG_BYTES_MAX, prepare, refused, run};
    use crate::beneath::Root;
    use crate::blocking::tests::HANG;
    use crate::error::ToolError;

    const BOX: &str = r##"placemat-board version=1

rect "a" {
    at 0 0
    seed 1
    size 200 100
    fill none
    stroke "#1e1e1e" width=2 roughness=1 dash=solid
    z "a1"
}
"##;

    fn job() -> Job {
        Job {
            rel: "a.board".into(),
            revision: "0".repeat(16),
            board: placemat_core::board::load(BOX.as_bytes()).unwrap().board,
            view: View::new(None, 256),
        }
    }

    /// Limits whose hook reports each stop check on the receiver, then holds it until the
    /// sender is dropped (which a failing test does as it unwinds). A gate left shut past the
    /// hang guard panics by name, so a hook run inline on the test's runtime cannot hang it.
    fn gated(
        deadline: Duration,
        queue_wait: Duration,
    ) -> (
        Limits,
        mpsc::Sender<()>,
        tokio::sync::mpsc::UnboundedReceiver<()>,
    ) {
        let (release, held) = mpsc::channel::<()>();
        let held = Mutex::new(held);
        let (tell, heard) = tokio::sync::mpsc::unbounded_channel();
        let hook = move || {
            let _ = tell.send(());
            let waited = held.lock().unwrap().recv_timeout(HANG);
            if waited == Err(mpsc::RecvTimeoutError::Timeout) {
                panic!("the stop gate was never opened");
            }
        };
        let limits = Limits {
            deadline,
            queue_wait,
            hook: Some(Hook(Arc::new(hook))),
            png_bytes_max: PNG_BYTES_MAX,
        };
        (limits, release, heard)
    }

    async fn finish(limits: &Limits, permits: &Arc<Semaphore>, ct: &CancellationToken) -> Ended {
        let call = run(|| Ok(job()), limits, Arc::clone(permits), ct.clone());
        tokio::time::timeout(HANG, call)
            .await
            .expect("run did not end in time")
    }

    /// The spawned call's answer, or a panic naming what never ended.
    async fn ended_in_time(call: tokio::task::JoinHandle<Ended>) -> Ended {
        tokio::time::timeout(HANG, call)
            .await
            .expect("the spawned run did not end in time")
            .expect("the spawned run panicked")
    }

    /// The permit comes back before the hang guard.
    async fn freed(permits: &Arc<Semaphore>) {
        let back = tokio::time::timeout(HANG, permits.acquire()).await;
        assert!(back.is_ok_and(|p| p.is_ok()), "the worker kept the permit");
    }

    #[tokio::test]
    async fn a_render_answers_and_gives_the_permit_back() {
        let permits = Arc::new(Semaphore::new(1));
        let ended = finish(&Limits::default(), &permits, &CancellationToken::new()).await;
        assert!(matches!(ended, Ended::Answer(Ok(_))));
        assert_eq!(permits.available_permits(), 1);
    }

    #[tokio::test]
    async fn the_deadline_answers_timed_out_while_the_worker_keeps_the_permit() {
        let (limits, release, mut heard) =
            gated(Duration::from_millis(200), Duration::from_secs(60));
        let permits = Arc::new(Semaphore::new(1));
        let ended = finish(&limits, &permits, &CancellationToken::new()).await;
        assert!(matches!(ended, Ended::Answer(Err(ToolError::TimedOut))));
        first_check(&mut heard).await;
        assert_eq!(
            permits.available_permits(),
            0,
            "the held worker gave its permit back"
        );
        drop(release);
        freed(&permits).await;
    }

    #[tokio::test]
    async fn a_zero_deadline_is_timed_out_whichever_side_sees_it_first() {
        let permits = Arc::new(Semaphore::new(1));
        let limits = Limits {
            deadline: Duration::ZERO,
            ..Limits::default()
        };
        let ended = finish(&limits, &permits, &CancellationToken::new()).await;
        assert!(matches!(ended, Ended::Answer(Err(ToolError::TimedOut))));
        freed(&permits).await;
    }

    #[tokio::test]
    async fn a_cancel_ends_the_call_without_timed_out_and_the_worker_then_stops() {
        let (limits, release, mut heard) = gated(Duration::from_secs(60), Duration::from_secs(60));
        let permits = Arc::new(Semaphore::new(1));
        let ct = CancellationToken::new();
        let call = tokio::spawn({
            let (permits, ct) = (Arc::clone(&permits), ct.clone());
            async move { run(|| Ok(job()), &limits, permits, ct).await }
        });
        first_check(&mut heard).await;
        ct.cancel();
        let ended = ended_in_time(call).await;
        assert!(matches!(ended, Ended::Cancelled));
        drop(release);
        freed(&permits).await;
    }

    #[tokio::test]
    async fn a_queued_call_answers_busy_after_its_wait_and_ends_at_once_on_cancel() {
        let permits = Arc::new(Semaphore::new(1));
        let _held = Arc::clone(&permits).acquire_owned().await.unwrap();
        let short = Limits {
            queue_wait: Duration::from_millis(100),
            ..Limits::default()
        };
        let ended = finish(&short, &permits, &CancellationToken::new()).await;
        assert!(matches!(ended, Ended::Answer(Err(ToolError::Busy))));
        // A 60 s wait that a cancel ends inside the hang guard.
        let long = Limits {
            queue_wait: Duration::from_secs(60),
            ..Limits::default()
        };
        let ct = CancellationToken::new();
        let call = tokio::spawn({
            let (permits, ct) = (Arc::clone(&permits), ct.clone());
            async move { run(|| Ok(job()), &long, permits, ct).await }
        });
        ct.cancel();
        let ended = ended_in_time(call).await;
        assert!(matches!(ended, Ended::Cancelled));
    }

    #[tokio::test]
    async fn a_worker_that_panics_answers_internal_and_frees_the_permit() {
        let permits = Arc::new(Semaphore::new(1));
        // black_box keeps the closure's return type `()` under edition 2024's never-type fallback.
        let hook = Hook(Arc::new(|| {
            if std::hint::black_box(true) {
                panic!("a hook that fails")
            }
        }));
        let limits = Limits {
            hook: Some(hook),
            ..Limits::default()
        };
        let ended = finish(&limits, &permits, &CancellationToken::new()).await;
        assert!(matches!(ended, Ended::Answer(Err(ToolError::Internal))));
        assert_eq!(permits.available_permits(), 1);
    }

    #[test]
    fn each_core_refusal_has_its_code() {
        let too_large = |cap| ExportError::TooLarge {
            width: 1,
            height: 1,
            cap,
        };
        for (error, body) in [
            (ExportError::Empty, json!({"error": {"code": "empty"}})),
            (
                too_large(Cap::Detail),
                json!({"error": {"code": "too_large", "cap": "detail"}}),
            ),
            (
                too_large(Cap::Pixels),
                json!({"error": {"code": "too_large", "cap": "pixels"}}),
            ),
            (ExportError::Render, json!({"error": {"code": "internal"}})),
        ] {
            let Failed::Tool(e) = refused(error) else {
                panic!("not a tool error")
            };
            assert_eq!(e.body(), body);
        }
        assert!(matches!(refused(ExportError::Cancelled), Failed::Stopped));
    }

    /// Elements in a board that every stop test must cut short.
    const N: usize = 50;

    /// `n` boxes of `side` units stacked at the origin, so all of them fall in the whole-board
    /// view; cross-hatched ones are the costliest to draw.
    fn boxes(n: usize, side: i32, hatched: bool, width: u16) -> Board {
        let mut b = Board::new();
        for i in 0..n {
            let mut body = Boxed::new(Point::new(0, 0), Size::new(side, side));
            if hatched {
                body.fill = Fill::Colour {
                    colour: Colour::rgb(0xa5, 0xd8, 0xff),
                    style: FillStyle::CrossHatch,
                };
            }
            let id = ElementId::new(&format!("w{i:05}")).unwrap();
            let z = b.next_z().unwrap();
            let mut e = Element::new(id, Seed::new(1).unwrap(), z, Kind::Rect(body));
            e.stroke.width = width;
            b.insert(e).unwrap();
        }
        b
    }

    fn many() -> Job {
        Job {
            board: boxes(N, 200, false, 20),
            ..job()
        }
    }

    /// Limits whose hook counts every stop check, reports it on the receiver and holds it
    /// until the sender is dropped. A gate left shut past the hang guard panics by name.
    fn counted(
        deadline: Duration,
    ) -> (
        Limits,
        Arc<AtomicUsize>,
        mpsc::Sender<()>,
        tokio::sync::mpsc::UnboundedReceiver<()>,
    ) {
        let (open, held) = mpsc::channel::<()>();
        let held = Mutex::new(held);
        let (tell, heard) = tokio::sync::mpsc::unbounded_channel();
        let count = Arc::new(AtomicUsize::new(0));
        let hook = {
            let count = Arc::clone(&count);
            move || {
                count.fetch_add(1, Ordering::SeqCst);
                let _ = tell.send(());
                let waited = held.lock().unwrap().recv_timeout(HANG);
                if waited == Err(mpsc::RecvTimeoutError::Timeout) {
                    panic!("the stop gate was never opened");
                }
            }
        };
        let limits = Limits {
            deadline,
            hook: Some(Hook(Arc::new(hook))),
            ..Limits::default()
        };
        (limits, count, open, heard)
    }

    async fn first_check(heard: &mut tokio::sync::mpsc::UnboundedReceiver<()>) {
        let reached = tokio::time::timeout(HANG, heard.recv()).await;
        assert!(
            matches!(reached, Ok(Some(()))),
            "the worker never reached a stop check"
        );
    }

    #[tokio::test]
    async fn a_deadline_stops_the_worker_before_it_draws_every_element() {
        let (limits, count, open, mut heard) = counted(Duration::from_millis(200));
        let permits = Arc::new(Semaphore::new(1));
        let call = run(
            || Ok(many()),
            &limits,
            Arc::clone(&permits),
            CancellationToken::new(),
        );
        let ended = tokio::time::timeout(HANG, call)
            .await
            .expect("run did not end in time");
        assert!(matches!(ended, Ended::Answer(Err(ToolError::TimedOut))));
        first_check(&mut heard).await;
        drop(open);
        freed(&permits).await;
        let checks = count.load(Ordering::SeqCst);
        assert!(checks < N, "{checks} stop checks for {N} elements");
    }

    #[tokio::test]
    async fn a_cancel_stops_the_worker_before_it_draws_every_element() {
        let (limits, count, open, mut heard) = counted(Duration::from_secs(60));
        let permits = Arc::new(Semaphore::new(1));
        let ct = CancellationToken::new();
        let call = tokio::spawn({
            let (permits, ct) = (Arc::clone(&permits), ct.clone());
            async move { run(|| Ok(many()), &limits, permits, ct).await }
        });
        first_check(&mut heard).await;
        ct.cancel();
        let ended = ended_in_time(call).await;
        assert!(matches!(ended, Ended::Cancelled));
        drop(open);
        freed(&permits).await;
        let checks = count.load(Ordering::SeqCst);
        assert!(checks < N, "{checks} stop checks for {N} elements");
    }

    #[tokio::test]
    async fn a_queued_call_never_prepares_its_board() {
        let permits = Arc::new(Semaphore::new(1));
        let _held = Arc::clone(&permits).acquire_owned().await.unwrap();
        let limits = Limits {
            queue_wait: Duration::from_millis(100),
            ..Limits::default()
        };
        let prepared = Arc::new(AtomicUsize::new(0));
        let call = run(
            {
                let prepared = Arc::clone(&prepared);
                move || {
                    prepared.fetch_add(1, Ordering::SeqCst);
                    Ok(job())
                }
            },
            &limits,
            Arc::clone(&permits),
            CancellationToken::new(),
        );
        let ended = tokio::time::timeout(HANG, call)
            .await
            .expect("run did not end in time");
        assert!(matches!(ended, Ended::Answer(Err(ToolError::Busy))));
        assert_eq!(
            prepared.load(Ordering::SeqCst),
            0,
            "a queued call read its board"
        );
    }

    #[tokio::test]
    async fn a_board_of_heavy_boxes_read_from_disk_stops_soon_after_its_deadline() {
        const HEAVY: usize = 3000;
        // The worker stops only between boxes. A 2-unit stroke spaces the fill lines 8 units
        // apart, a quarter of a hairline's count, so each box stays short at the smallest side.
        let dir = tempfile::tempdir().unwrap();
        let text = placemat_core::board::write(&boxes(HEAVY, 4000, true, 20)).unwrap();
        std::fs::write(dir.path().join("h.board"), text).unwrap();
        let root = Root::new(std::fs::canonicalize(dir.path()).unwrap());
        let count = Arc::new(AtomicUsize::new(0));
        let limits = Limits {
            deadline: Duration::from_secs(1),
            hook: Some(Hook(Arc::new({
                let count = Arc::clone(&count);
                move || {
                    count.fetch_add(1, Ordering::SeqCst);
                }
            }))),
            ..Limits::default()
        };
        let permits = Arc::new(Semaphore::new(1));
        let started = Instant::now();
        let read = move || {
            root.open()
                .and_then(|root| prepare(&root, "h.board", None, Some(256)))
        };
        let call = run(
            read,
            &limits,
            Arc::clone(&permits),
            CancellationToken::new(),
        );
        let ended = tokio::time::timeout(HANG, call)
            .await
            .expect("run did not end in time");
        assert!(matches!(ended, Ended::Answer(Err(ToolError::TimedOut))));
        freed(&permits).await;
        let (spent, checks) = (started.elapsed(), count.load(Ordering::SeqCst));
        assert!(spent < Duration::from_secs(10), "the worker ran {spent:?}");
        assert!(checks < HEAVY, "{checks} stop checks for {HEAVY} elements");
    }
}
