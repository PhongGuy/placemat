//! Runs a tool body on a lane under a read permit, so a slow read never holds the runtime
//! thread and at most `READS_MAX` reads run at once.

use std::fmt;
use std::sync::Arc;

use rmcp::ErrorData;
use rmcp::model::CallToolResult;
use serde_json::Value;
use tokio::sync::Semaphore;

use crate::error::{ToolError, answer};
use crate::lanes::Lanes;

/// The most tool bodies that run at once; the rest wait for a permit.
pub(crate) const READS_MAX: usize = 2;

/// Where a call has got to, as a test hook sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stage {
    /// Asked for a permit.
    Queued,
    /// Holds a permit, on a lane, before the work.
    Running,
}

/// Called at each stage; tests use it to hold a read where they can watch it.
#[derive(Clone)]
pub(crate) struct Hook(pub(crate) Arc<dyn Fn(Stage) + Send + Sync>);

impl fmt::Debug for Hook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Hook")
    }
}

/// Runs `work` on one of `lanes` once a permit from `reads` is free and answers its result.
/// The permit goes with the work, so a caller that stops waiting does not free it before the
/// work ends. A closed semaphore, a panic in the work or a lane that cannot start answers
/// `internal`.
pub(crate) async fn run(
    lanes: Lanes,
    reads: Arc<Semaphore>,
    hook: Option<Hook>,
    work: impl FnOnce() -> Result<Value, ToolError> + Send + 'static,
) -> Result<CallToolResult, ErrorData> {
    if let Some(hook) = &hook {
        (hook.0)(Stage::Queued);
    }
    let Ok(permit) = reads.acquire_owned().await else {
        return answer(Err(ToolError::Internal));
    };
    let worker = lanes.run(permit, move || {
        if let Some(hook) = &hook {
            (hook.0)(Stage::Running);
        }
        work()
    });
    answer(match worker.await {
        Ok(Ok(result)) => result,
        Ok(Err(_)) | Err(_) => Err(ToolError::Internal),
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use serde_json::json;
    use tokio::sync::Semaphore;
    use tokio::sync::mpsc::error::TryRecvError;
    use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

    use super::{Hook, READS_MAX, Stage, run};
    use crate::lanes::Lanes;

    /// Only guards against a hang.
    pub(crate) const HANG: Duration = Duration::from_secs(20);

    /// A hook that reports every stage on the receiver and holds each running read until the
    /// sender sends once for it. A read held past the hang guard panics by name, so a read run
    /// inline on the test's runtime cannot hang it.
    pub(crate) fn gate() -> (Hook, Sender<()>, UnboundedReceiver<Stage>) {
        let (release, held) = channel::<()>();
        let held = Mutex::new(held);
        let (tell, heard) = unbounded_channel();
        let hook = Hook(Arc::new(move |stage: Stage| {
            let _ = tell.send(stage);
            if stage == Stage::Running {
                let waited = held.lock().map(|h| h.recv_timeout(HANG));
                if matches!(waited, Ok(Err(RecvTimeoutError::Timeout))) {
                    panic!("a running read was never released");
                }
            }
        }));
        (hook, release, heard)
    }

    pub(crate) async fn next(heard: &mut UnboundedReceiver<Stage>) -> Stage {
        let stage = tokio::time::timeout(HANG, heard.recv()).await;
        stage
            .ok()
            .flatten()
            .unwrap_or_else(|| panic!("no stage within {HANG:?}"))
    }

    fn reads() -> Arc<Semaphore> {
        Arc::new(Semaphore::new(READS_MAX))
    }

    #[tokio::test]
    async fn a_third_read_waits_until_one_of_two_running_reads_ends() {
        let (hook, release, mut heard) = gate();
        let reads = reads();
        let calls: Vec<_> = (0..3)
            .map(|n| {
                tokio::spawn(run(
                    Lanes::default(),
                    Arc::clone(&reads),
                    Some(hook.clone()),
                    move || Ok(json!({"n": n})),
                ))
            })
            .collect();
        let (mut queued, mut running) = (0, 0);
        while queued < 3 || running < 2 {
            match next(&mut heard).await {
                Stage::Queued => queued += 1,
                Stage::Running => running += 1,
            }
        }
        // Both permits are held by reads blocked in the hook, so the third cannot have started.
        assert_eq!(reads.available_permits(), 0);
        assert_eq!(heard.try_recv(), Err(TryRecvError::Empty));
        release.send(()).unwrap();
        assert_eq!(next(&mut heard).await, Stage::Running);
        release.send(()).unwrap();
        release.send(()).unwrap();
        for call in calls {
            let result = tokio::time::timeout(HANG, call)
                .await
                .expect("a read did not end in time")
                .unwrap()
                .unwrap();
            assert_ne!(result.is_error, Some(true));
        }
        assert_eq!(reads.available_permits(), READS_MAX);
    }

    #[tokio::test]
    async fn a_read_whose_caller_left_keeps_its_permit_until_the_work_ends() {
        let (hook, release, mut heard) = gate();
        let reads = reads();
        let call = tokio::spawn(run(
            Lanes::default(),
            Arc::clone(&reads),
            Some(hook),
            || Ok(json!({})),
        ));
        while next(&mut heard).await != Stage::Running {}
        call.abort();
        assert!(
            call.await.unwrap_err().is_cancelled(),
            "the call was not cancelled"
        );
        assert_eq!(reads.available_permits(), READS_MAX - 1);
        release.send(()).unwrap();
        let all = tokio::time::timeout(HANG, reads.acquire_many(READS_MAX as u32)).await;
        assert!(matches!(all, Ok(Ok(_))), "the permit never came back");
    }

    #[tokio::test]
    async fn a_panic_in_the_work_answers_internal_and_frees_its_permit() {
        let reads = reads();
        let result = run(Lanes::default(), Arc::clone(&reads), None, || {
            panic!("payload that may quote a board")
        })
        .await
        .unwrap();
        let text = &result.content[0].as_text().unwrap().text;
        assert_eq!(result.is_error, Some(true));
        assert!(text.contains(r#"{"error":{"code":"internal"}}"#), "{text}");
        assert!(!text.contains("payload"), "{text}");
        assert_eq!(reads.available_permits(), READS_MAX);
    }
}
