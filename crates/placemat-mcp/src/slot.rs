//! The write slot: one write runs at a time on a lane, with a wait for the slot,
//! a deadline from the moment it is taken, and the client's cancel.

use std::sync::Arc;
use std::time::{Duration, Instant};

use rmcp::ErrorData;
use rmcp::model::CallToolResult;
use serde_json::Value;
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

use crate::error::{self, ToolError};
use crate::lanes::Lanes;

/// How long a write may run before its call answers `timed_out`.
pub(crate) const DEADLINE: Duration = Duration::from_secs(10);

/// How long a write waits for the slot before its call answers `busy`.
pub(crate) const QUEUE_WAIT: Duration = Duration::from_secs(10);

/// The deadline and the queue wait of one session's writes.
#[derive(Clone, Debug)]
pub(crate) struct Limits {
    /// From the moment the slot is taken to `timed_out`.
    pub(crate) deadline: Duration,
    /// From the call to `busy`, while another write holds the slot.
    pub(crate) queue_wait: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            deadline: DEADLINE,
            queue_wait: QUEUE_WAIT,
        }
    }
}

/// Why a write's work ended without a body.
#[derive(Debug)]
pub(crate) enum Failed {
    /// The work saw `stop` and gave up, leaving nothing behind.
    Stopped,
    /// The work failed with an answer of its own.
    Tool(ToolError),
}

impl From<ToolError> for Failed {
    fn from(error: ToolError) -> Self {
        Failed::Tool(error)
    }
}

/// How a write's call ended.
#[derive(Debug)]
pub(crate) enum Ended {
    /// The call answers this.
    Answer(Result<Value, ToolError>),
    /// The client cancelled the call, which gets no answer.
    Cancelled,
}

/// The usual fenced answer (`error::answer`); `Cancelled` is
/// `Err(ErrorData::internal_error("the call was cancelled", None))`, which rmcp drops.
pub(crate) fn answer(ended: Ended) -> Result<CallToolResult, ErrorData> {
    match ended {
        Ended::Answer(result) => error::answer(result),
        Ended::Cancelled => Err(ErrorData::internal_error("the call was cancelled", None)),
    }
}

/// Runs `work` on one of `lanes` once the one permit is free. The wait for the permit ends
/// in `busy`; the deadline starts at the permit and ends the call in `timed_out` at once, while
/// the worker runs on with the permit. `work` is handed `stop`, true from the deadline or a
/// cancel on.
pub(crate) async fn run(
    work: impl FnOnce(&dyn Fn() -> bool) -> Result<Value, Failed> + Send + 'static,
    limits: &Limits,
    lanes: Lanes,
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
    let deadline = Instant::now() + limits.deadline;
    let stop = {
        let ct = ct.clone();
        move || ct.is_cancelled() || Instant::now() >= deadline
    };
    // The worker owns the permit, so two writes never overlap even after a call has answered.
    let worker = lanes.run(permit, move || work(&stop));
    tokio::select! {
        biased;
        () = ct.cancelled() => Ended::Cancelled,
        joined = worker => match joined {
            Ok(Ok(Ok(body))) => Ended::Answer(Ok(body)),
            // The work stops for the deadline and for a cancel alike; the token says which.
            Ok(Ok(Err(Failed::Stopped))) if ct.is_cancelled() => Ended::Cancelled,
            Ok(Ok(Err(Failed::Stopped))) => Ended::Answer(Err(ToolError::TimedOut)),
            Ok(Ok(Err(Failed::Tool(error)))) => Ended::Answer(Err(error)),
            // The work panicked, or its lane could not start.
            Ok(Err(_)) | Err(_) => Ended::Answer(Err(ToolError::Internal)),
        },
        () = tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)) => {
            Ended::Answer(Err(ToolError::TimedOut))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, mpsc};
    use std::time::{Duration, Instant};

    use serde_json::{Value, json};
    use tokio::sync::Semaphore;
    use tokio::sync::mpsc::UnboundedReceiver;
    use tokio_util::sync::CancellationToken;

    use super::{Ended, Failed, Limits, answer, run};
    use crate::blocking::tests::HANG;
    use crate::error::ToolError;
    use crate::lanes::Lanes;

    fn limits(deadline: Duration, queue_wait: Duration) -> Limits {
        Limits {
            deadline,
            queue_wait,
        }
    }

    fn slot() -> Arc<Semaphore> {
        Arc::new(Semaphore::new(1))
    }

    type Work = Box<dyn FnOnce(&dyn Fn() -> bool) -> Result<Value, Failed> + Send>;

    /// Work that says it began, waits to be released, then answers what `stop` says.
    fn held() -> (Work, UnboundedReceiver<()>, mpsc::Sender<()>) {
        let (began, heard) = tokio::sync::mpsc::unbounded_channel();
        let (release, gate) = mpsc::channel::<()>();
        let work: Work = Box::new(move |stop: &dyn Fn() -> bool| {
            let _ = began.send(());
            // A dropped sender opens the gate too, so a failing test leaves no worker held.
            if gate.recv_timeout(HANG) == Err(mpsc::RecvTimeoutError::Timeout) {
                panic!("the work was never released");
            }
            if stop() {
                Err(Failed::Stopped)
            } else {
                Ok(json!({"stopped": false}))
            }
        });
        (work, heard, release)
    }

    async fn began(heard: &mut UnboundedReceiver<()>) {
        let reached = tokio::time::timeout(HANG, heard.recv()).await;
        assert!(matches!(reached, Ok(Some(()))), "the work never began");
    }

    async fn in_time<T>(call: impl Future<Output = T>) -> T {
        tokio::time::timeout(HANG, call)
            .await
            .expect("the call did not end in time")
    }

    /// The permit comes back before the hang guard.
    async fn freed(permits: &Arc<Semaphore>) {
        let back = tokio::time::timeout(HANG, permits.acquire()).await;
        assert!(back.is_ok_and(|p| p.is_ok()), "the worker kept the permit");
    }

    #[tokio::test]
    async fn a_write_answers_and_gives_the_slot_back() {
        let permits = slot();
        let ct = CancellationToken::new();
        let work = |stop: &dyn Fn() -> bool| Ok(json!({"stopped": stop()}));
        let ended = in_time(run(
            work,
            &Limits::default(),
            Lanes::default(),
            Arc::clone(&permits),
            ct,
        ))
        .await;
        let Ended::Answer(Ok(body)) = ended else {
            panic!("{ended:?}")
        };
        assert_eq!(body, json!({"stopped": false}));
        freed(&permits).await;
        // A failure of the work's own is passed on as it is.
        let ct = CancellationToken::new();
        let work = |_: &dyn Fn() -> bool| Err(ToolError::NotFound.into());
        let ended = in_time(run(
            work,
            &Limits::default(),
            Lanes::default(),
            Arc::clone(&permits),
            ct,
        ))
        .await;
        assert!(
            matches!(ended, Ended::Answer(Err(ToolError::NotFound))),
            "{ended:?}"
        );
    }

    #[tokio::test]
    async fn a_second_write_waits_its_queue_wait_then_answers_busy() {
        let permits = slot();
        let (work, mut heard, release) = held();
        let long = limits(HANG, HANG);
        let first = tokio::spawn({
            let permits = Arc::clone(&permits);
            async move {
                run(
                    work,
                    &long,
                    Lanes::default(),
                    permits,
                    CancellationToken::new(),
                )
                .await
            }
        });
        began(&mut heard).await;
        let ran = Arc::new(AtomicBool::new(false));
        let second = {
            let ran = Arc::clone(&ran);
            move |_: &dyn Fn() -> bool| {
                ran.store(true, Ordering::SeqCst);
                Ok(json!({}))
            }
        };
        let short = limits(HANG, Duration::from_millis(200));
        let waited = Instant::now();
        let ended = in_time(run(
            second,
            &short,
            Lanes::default(),
            Arc::clone(&permits),
            CancellationToken::new(),
        ))
        .await;
        assert!(
            matches!(ended, Ended::Answer(Err(ToolError::Busy))),
            "{ended:?}"
        );
        assert!(
            waited.elapsed() >= Duration::from_millis(200),
            "busy before the wait"
        );
        assert!(!ran.load(Ordering::SeqCst), "a busy call ran its work");
        release.send(()).unwrap();
        let ended = in_time(first).await.unwrap();
        assert!(matches!(ended, Ended::Answer(Ok(_))), "{ended:?}");
        freed(&permits).await;
    }

    #[tokio::test]
    async fn a_write_past_its_deadline_times_out_at_once_and_keeps_the_slot_until_it_ends() {
        let permits = slot();
        let (work, mut heard, release) = held();
        let short = limits(Duration::from_millis(200), HANG);
        let ended = in_time(run(
            work,
            &short,
            Lanes::default(),
            Arc::clone(&permits),
            CancellationToken::new(),
        ))
        .await;
        assert!(
            matches!(ended, Ended::Answer(Err(ToolError::TimedOut))),
            "{ended:?}"
        );
        began(&mut heard).await;
        // The worker is still held, so the slot is still taken and the next call is busy.
        assert_eq!(permits.available_permits(), 0);
        let next = |_: &dyn Fn() -> bool| Ok(json!({}));
        let brief = limits(HANG, Duration::from_millis(100));
        let ended = in_time(run(
            next,
            &brief,
            Lanes::default(),
            Arc::clone(&permits),
            CancellationToken::new(),
        ))
        .await;
        assert!(
            matches!(ended, Ended::Answer(Err(ToolError::Busy))),
            "{ended:?}"
        );
        release.send(()).unwrap();
        freed(&permits).await;
    }

    #[tokio::test]
    async fn work_that_stops_is_timed_out_at_the_deadline_and_unanswered_on_a_cancel() {
        // A zero deadline: the work sees stop, and whichever side notices first says timed_out.
        let permits = slot();
        let (work, _heard, release) = held();
        drop(release);
        let zero = limits(Duration::ZERO, HANG);
        let ended = in_time(run(
            work,
            &zero,
            Lanes::default(),
            Arc::clone(&permits),
            CancellationToken::new(),
        ))
        .await;
        assert!(
            matches!(ended, Ended::Answer(Err(ToolError::TimedOut))),
            "{ended:?}"
        );
        freed(&permits).await;
        // A cancel while the work runs: the call ends at once, and the work is told to stop.
        let (began_tx, mut heard) = tokio::sync::mpsc::unbounded_channel();
        let (release, gate) = mpsc::channel::<()>();
        let (saw_tx, saw) = mpsc::channel();
        let work = move |stop: &dyn Fn() -> bool| {
            let _ = began_tx.send(());
            let _ = gate.recv_timeout(HANG);
            let _ = saw_tx.send(stop());
            Err(Failed::Stopped)
        };
        let ct = CancellationToken::new();
        let call = tokio::spawn({
            let (permits, ct) = (Arc::clone(&permits), ct.clone());
            async move { run(work, &limits(HANG, HANG), Lanes::default(), permits, ct).await }
        });
        began(&mut heard).await;
        ct.cancel();
        let ended = in_time(call).await.unwrap();
        assert!(matches!(ended, Ended::Cancelled), "{ended:?}");
        assert_eq!(
            permits.available_permits(),
            0,
            "the worker still holds the slot"
        );
        release.send(()).unwrap();
        assert_eq!(saw.recv_timeout(HANG), Ok(true), "stop after a cancel");
        freed(&permits).await;
    }

    #[tokio::test]
    async fn a_cancel_while_queued_ends_the_call_at_once_and_its_work_never_runs() {
        let permits = slot();
        let taken = Arc::clone(&permits).acquire_owned().await.unwrap();
        let ran = Arc::new(AtomicBool::new(false));
        let work = {
            let ran = Arc::clone(&ran);
            move |_: &dyn Fn() -> bool| {
                ran.store(true, Ordering::SeqCst);
                Ok(json!({}))
            }
        };
        let ct = CancellationToken::new();
        let long = limits(HANG, HANG);
        let call = run(
            work,
            &long,
            Lanes::default(),
            Arc::clone(&permits),
            ct.clone(),
        );
        tokio::pin!(call);
        // Poll once: with the permit taken and the token live, pending can only mean queued.
        tokio::select! {
            biased;
            ended = &mut call => panic!("the call ended before it was queued: {ended:?}"),
            () = std::future::ready(()) => {}
        }
        ct.cancel();
        let ended = in_time(call).await;
        assert!(matches!(ended, Ended::Cancelled), "{ended:?}");
        drop(taken);
        freed(&permits).await;
        assert!(!ran.load(Ordering::SeqCst), "a cancelled queued call ran");
    }

    #[test]
    fn an_answer_is_fenced_and_a_cancelled_call_is_a_protocol_error() {
        let ok = answer(Ended::Answer(Ok(json!({"path": "a.board"})))).unwrap();
        let text = &ok.content[0].as_text().unwrap().text;
        assert_ne!(ok.is_error, Some(true), "{text}");
        assert!(text.contains(r#"{"path":"a.board"}"#), "{text}");
        let busy = answer(Ended::Answer(Err(ToolError::Busy))).unwrap();
        let text = &busy.content[0].as_text().unwrap().text;
        assert_eq!(busy.is_error, Some(true), "{text}");
        assert!(text.contains(r#"{"error":{"code":"busy"}}"#), "{text}");
        assert!(
            answer(Ended::Cancelled).is_err(),
            "a cancelled call answered"
        );
    }

    #[tokio::test]
    async fn work_that_panics_answers_internal_and_frees_the_slot() {
        let permits = slot();
        let work = |_: &dyn Fn() -> bool| -> Result<Value, Failed> {
            panic!("payload that may quote a board")
        };
        let ct = CancellationToken::new();
        let ended = in_time(run(
            work,
            &Limits::default(),
            Lanes::default(),
            Arc::clone(&permits),
            ct,
        ))
        .await;
        assert!(
            matches!(ended, Ended::Answer(Err(ToolError::Internal))),
            "{ended:?}"
        );
        freed(&permits).await;
    }
}
