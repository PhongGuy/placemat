//! Lanes: numbered worker threads for the calls that read, draw or write boards. A job takes the
//! lowest-numbered free lane, so calls made in turn share one thread. An allocator that keeps
//! freed memory per thread then keeps one large board's worth, not one for every thread.

use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::{OwnedSemaphorePermit, oneshot};

/// How long a lane waits for its next job before its thread ends.
pub(crate) const IDLE: Duration = Duration::from_secs(10);

/// The stack of a lane's thread, the size tokio gives its blocking threads.
const STACK: usize = 2 << 20;

/// The work of a job panicked.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Panicked;

/// Does its work, then calls what it is given to mark its lane free.
type Job = Box<dyn FnOnce(&dyn Fn()) + Send>;

/// A running thread and whether it has a job.
struct Lane {
    jobs: Sender<Job>,
    busy: bool,
}

/// The lanes by number; `None` is a number whose thread has ended.
type Table = Mutex<Vec<Option<Lane>>>;

/// A handle on one set of lanes, shared by its clones. The permits its callers hold are the only
/// limit on how many lanes there are.
#[derive(Clone)]
pub(crate) struct Lanes {
    table: Arc<Table>,
    idle: Duration,
    stack: usize,
    release: fn(),
}

impl Default for Lanes {
    fn default() -> Self {
        Lanes::new(IDLE, || {})
    }
}

impl fmt::Debug for Lanes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Lanes")
    }
}

impl Lanes {
    /// Lanes that end after `idle` without a job. `release` runs on the last one's thread each
    /// time none is left; a job may arrive, or another release run, while it does.
    pub(crate) fn new(idle: Duration, release: fn()) -> Self {
        Lanes::with(idle, STACK, release)
    }

    /// The same, on `stack` bytes of stack.
    fn with(idle: Duration, stack: usize, release: fn()) -> Self {
        Lanes {
            table: Arc::default(),
            idle,
            stack,
            release,
        }
    }

    /// Runs `work` on the lowest-numbered free lane, or on a new one when all are busy, and sends
    /// its result. `permit` is released when the work ends, even if the caller has left. The
    /// answer closes without a result when no thread could be started.
    pub(crate) fn run<T: Send + 'static>(
        &self,
        permit: OwnedSemaphorePermit,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> oneshot::Receiver<Result<T, Panicked>> {
        let (send, answer) = oneshot::channel();
        // The lane is free before the permit or the answer can let the next call in; otherwise
        // that call would find it busy and open another.
        let job: Job = Box::new(move |free| {
            let done = catch_unwind(AssertUnwindSafe(work)).map_err(|_payload| Panicked);
            free();
            drop(permit);
            let _ = send.send(done);
        });
        // A job no lane took is dropped here, after the table is unlocked.
        drop(self.submit(job));
        answer
    }

    /// Hands `job` to a lane, or gives it back when no thread could be started.
    fn submit(&self, job: Job) -> Option<Job> {
        let mut table = lock(&self.table);
        let free = |lane: &Option<Lane>| lane.as_ref().is_some_and(|lane| !lane.busy);
        if let Some(lane) = table.iter_mut().find(|lane| free(lane)) {
            return hand(lane, job);
        }
        let number = table.iter().position(Option::is_none);
        let number = number.unwrap_or(table.len());
        let (jobs, queue) = channel();
        let (shared, idle, release) = (Arc::clone(&self.table), self.idle, self.release);
        let started = std::thread::Builder::new()
            .name(format!("lane-{number}"))
            .stack_size(self.stack)
            .spawn(move || serve(number, &shared, &queue, idle, release));
        if started.is_err() {
            return Some(job);
        }
        if number == table.len() {
            table.push(None);
        }
        let lane = table.get_mut(number)?;
        *lane = Some(Lane { jobs, busy: false });
        hand(lane, job)
    }
}

/// Marks the lane busy and sends it `job`. A lane whose thread is gone is taken off the table and
/// the job given back.
fn hand(slot: &mut Option<Lane>, job: Job) -> Option<Job> {
    let lane = slot.as_mut()?;
    lane.busy = true;
    let refused = lane.jobs.send(job).err()?;
    *slot = None;
    Some(refused.0)
}

/// A lane's thread: runs its jobs one by one until none comes for `idle`, then calls `release` if
/// it was the last lane.
fn serve(number: usize, table: &Table, queue: &Receiver<Job>, idle: Duration, release: fn()) {
    let free = || {
        if let Some(Some(lane)) = lock(table).get_mut(number) {
            lane.busy = false;
        }
    };
    loop {
        let job = match queue.recv_timeout(idle) {
            Ok(job) => job,
            Err(RecvTimeoutError::Disconnected) => return,
            // Jobs are sent under the lock, so with it held an empty queue stays empty until
            // the lane is off the table.
            Err(RecvTimeoutError::Timeout) => {
                let mut table = lock(table);
                let Ok(job) = queue.try_recv() else {
                    if let Some(lane) = table.get_mut(number) {
                        *lane = None;
                    }
                    let last = table.iter().all(Option::is_none);
                    // Unlocked first, so a call that comes during the release is not held up.
                    drop(table);
                    if last {
                        release();
                    }
                    return;
                };
                job
            }
        };
        job(&free);
    }
}

/// The table, also after a panic while it was locked: no change to it is ever left half made.
fn lock(table: &Table) -> MutexGuard<'_, Vec<Option<Lane>>> {
    table.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::pin::pin;
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::sync::{Arc, Mutex, OnceLock};
    use std::task::{Context, Wake, Waker};
    use std::thread::{ThreadId, current};
    use std::time::{Duration, Instant};

    use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot};

    use super::{Lanes, Panicked, STACK, lock};
    use crate::blocking::tests::HANG;

    /// A permit no other job is waiting for.
    fn permit() -> OwnedSemaphorePermit {
        Arc::new(Semaphore::new(1)).try_acquire_owned().unwrap()
    }

    async fn answer<T>(answer: oneshot::Receiver<Result<T, Panicked>>) -> Result<T, Panicked> {
        tokio::time::timeout(HANG, answer)
            .await
            .expect("a job did not end in time")
            .expect("a job was dropped")
    }

    /// The thread one more job runs on.
    async fn next_thread(lanes: &Lanes) -> ThreadId {
        answer(lanes.run(permit(), || current().id()))
            .await
            .unwrap()
    }

    /// A running job that tells its thread, then holds its lane until the sender sends or goes.
    fn hold(
        lanes: &Lanes,
        permit: OwnedSemaphorePermit,
    ) -> (
        ThreadId,
        Sender<()>,
        oneshot::Receiver<Result<(), Panicked>>,
    ) {
        let (tell, told) = channel();
        let (release, held) = channel::<()>();
        let answer = lanes.run(permit, move || {
            let _ = tell.send(current().id());
            let _ = held.recv_timeout(HANG);
        });
        let thread = told.recv_timeout(HANG).expect("the job never began");
        (thread, release, answer)
    }

    /// Runs its closure inside the first wake, on the thread that releases the permit or sends the
    /// answer and before it does anything more, so no test here depends on timing.
    struct AtWake(Mutex<Option<Box<dyn FnOnce() + Send>>>);

    impl Wake for AtWake {
        fn wake(self: Arc<Self>) {
            let act = self.0.lock().unwrap().take();
            if let Some(act) = act {
                act();
            }
        }
    }

    fn at_wake(act: impl FnOnce() + Send + 'static) -> Waker {
        Waker::from(Arc::new(AtWake(Mutex::new(Some(Box::new(act))))))
    }

    /// A waker that sends one more job, and the thread that job ran on.
    fn next_job(lanes: &Lanes) -> (Waker, Receiver<ThreadId>) {
        let (tell, told) = channel();
        let lanes = lanes.clone();
        let waker = at_wake(move || drop(lanes.run(permit(), move || tell.send(current().id()))));
        (waker, told)
    }

    fn open(lanes: &Lanes) -> usize {
        lock(&lanes.table).iter().flatten().count()
    }

    #[tokio::test]
    async fn jobs_in_turn_share_one_thread() {
        let lanes = Lanes::default();
        let mut threads = HashSet::new();
        for _ in 0..30 {
            threads.insert(next_thread(&lanes).await);
        }
        assert_eq!(threads.len(), 1);
    }

    #[test]
    fn the_lane_is_free_by_the_time_the_answer_is_sent() {
        let lanes = Lanes::default();
        let (thread, release, answer) = hold(&lanes, permit());
        let (waker, told) = next_job(&lanes);
        let mut answer = pin!(answer);
        assert!(
            answer
                .as_mut()
                .poll(&mut Context::from_waker(&waker))
                .is_pending()
        );
        release.send(()).unwrap();
        assert_eq!(told.recv_timeout(HANG), Ok(thread));
    }

    #[test]
    fn the_lane_is_free_by_the_time_the_permit_is_released() {
        let lanes = Lanes::default();
        let permits = Arc::new(Semaphore::new(1));
        let taken = Arc::clone(&permits).try_acquire_owned().unwrap();
        let (thread, release, _answer) = hold(&lanes, taken);
        let (waker, told) = next_job(&lanes);
        let mut queued = pin!(permits.acquire());
        assert!(
            queued
                .as_mut()
                .poll(&mut Context::from_waker(&waker))
                .is_pending()
        );
        release.send(()).unwrap();
        assert_eq!(told.recv_timeout(HANG), Ok(thread));
    }

    #[test]
    fn a_job_is_dropped_and_its_permit_released_by_the_time_the_answer_is_sent() {
        let lanes = Lanes::default();
        let permits = Arc::new(Semaphore::new(1));
        let taken = Arc::clone(&permits).try_acquire_owned().unwrap();
        let held = Arc::new(());
        let left = Arc::downgrade(&held);
        let (release, gate) = channel::<()>();
        let answer = lanes.run(taken, move || {
            let _held = &held;
            let _ = gate.recv_timeout(HANG);
        });
        let (tell, told) = channel();
        let waker = at_wake(move || {
            let _ = tell.send((left.strong_count(), permits.available_permits()));
        });
        let mut answer = pin!(answer);
        assert!(
            answer
                .as_mut()
                .poll(&mut Context::from_waker(&waker))
                .is_pending()
        );
        release.send(()).unwrap();
        assert_eq!(told.recv_timeout(HANG), Ok((0, 1)));
    }

    #[tokio::test]
    async fn a_held_lane_sends_the_next_job_to_another_and_is_first_again_once_free() {
        let lanes = Lanes::default();
        let (first, release, held) = hold(&lanes, permit());
        let second = next_thread(&lanes).await;
        assert_ne!(second, first);
        assert_eq!(next_thread(&lanes).await, second, "a third lane was opened");
        release.send(()).unwrap();
        answer(held).await.unwrap();
        assert_eq!(next_thread(&lanes).await, first);
    }

    #[tokio::test]
    async fn a_call_queued_for_the_permit_runs_on_the_lane_that_gave_it_back() {
        let lanes = Lanes::default();
        let permits = Arc::new(Semaphore::new(1));
        let taken = Arc::clone(&permits).try_acquire_owned().unwrap();
        let (first, release, _answer) = hold(&lanes, taken);
        let queued = tokio::spawn({
            let (lanes, permits) = (lanes.clone(), Arc::clone(&permits));
            async move {
                let permit = permits.acquire_owned().await.unwrap();
                answer(lanes.run(permit, || current().id())).await.unwrap()
            }
        });
        tokio::task::yield_now().await;
        release.send(()).unwrap();
        assert_eq!(queued.await.unwrap(), first);
    }

    #[tokio::test]
    async fn a_panic_is_answered_and_leaves_its_lane_and_permit_usable() {
        let lanes = Lanes::default();
        let first = next_thread(&lanes).await;
        let permits = Arc::new(Semaphore::new(1));
        let taken = Arc::clone(&permits).try_acquire_owned().unwrap();
        let failed = lanes.run(taken, || panic!("a job that fails"));
        assert_eq!(answer::<()>(failed).await, Err(Panicked));
        assert_eq!(permits.available_permits(), 1);
        assert_eq!(next_thread(&lanes).await, first);
    }

    #[tokio::test]
    async fn a_caller_that_left_does_not_keep_the_lane() {
        let lanes = Lanes::default();
        let permits = Arc::new(Semaphore::new(1));
        let taken = Arc::clone(&permits).try_acquire_owned().unwrap();
        let (first, release, answer) = hold(&lanes, taken);
        drop(answer);
        release.send(()).unwrap();
        let back = tokio::time::timeout(HANG, permits.acquire()).await;
        assert!(back.is_ok_and(|p| p.is_ok()), "the job kept its permit");
        assert_eq!(next_thread(&lanes).await, first);
    }

    #[tokio::test]
    async fn an_idle_lane_ends_and_the_next_job_gets_a_new_one() {
        let lanes = Lanes::with(Duration::from_millis(20), STACK, || {});
        let first = next_thread(&lanes).await;
        let ended = async {
            while open(&lanes) > 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(HANG, ended)
            .await
            .expect("the idle lane never ended");
        assert_ne!(next_thread(&lanes).await, first);
        // Counted with ended lanes, so it holds even if this one has ended by now.
        assert_eq!(lock(&lanes.table).len(), 1, "the number was not used again");
    }

    /// The lanes' idle time in the tests that wait for a release.
    const SHORT: Duration = Duration::from_millis(50);

    /// What a release noted, in a static of its own test: a release is a plain function.
    type Noted<T> = Mutex<Vec<T>>;

    /// Waits for the first note, then one more idle time for any that should not follow.
    async fn noted<T: Clone>(notes: &Noted<T>) -> Vec<T> {
        let first = async {
            while notes.lock().unwrap().is_empty() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(HANG, first)
            .await
            .expect("nothing was released");
        tokio::time::sleep(SHORT).await;
        notes.lock().unwrap().clone()
    }

    #[tokio::test]
    async fn the_release_runs_once_when_the_last_of_two_lanes_ends() {
        static NOTES: Noted<ThreadId> = Mutex::new(Vec::new());
        let lanes = Lanes::with(SHORT, STACK, || NOTES.lock().unwrap().push(current().id()));
        let (held, release, answer) = hold(&lanes, permit());
        assert_ne!(next_thread(&lanes).await, held);
        let ended = async {
            while open(&lanes) > 1 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(HANG, ended)
            .await
            .expect("the free lane never ended");
        release.send(()).unwrap();
        self::answer(answer).await.unwrap();
        assert_eq!(noted(&NOTES).await, [held]);
    }

    #[tokio::test]
    async fn a_job_sent_from_the_release_runs() {
        static LANES: OnceLock<Lanes> = OnceLock::new();
        static NOTES: Noted<bool> = Mutex::new(Vec::new());
        // The job's own lane ends and releases again, so only the first release sends one.
        fn release() {
            static SENT: OnceLock<()> = OnceLock::new();
            if SENT.set(()).is_ok() {
                let (tell, told) = channel();
                drop(LANES.get().unwrap().run(permit(), move || tell.send(())));
                let ran = told.recv_timeout(HANG).is_ok();
                NOTES.lock().unwrap().push(ran);
            }
        }
        let lanes = LANES.get_or_init(|| Lanes::with(SHORT, STACK, release));
        next_thread(lanes).await;
        assert_eq!(noted(&NOTES).await, [true]);
    }

    #[tokio::test]
    async fn the_release_waits_for_the_running_job_and_then_the_idle_time() {
        static NOTES: Noted<Instant> = Mutex::new(Vec::new());
        let lanes = Lanes::with(SHORT, STACK, || NOTES.lock().unwrap().push(Instant::now()));
        let ended = answer(lanes.run(permit(), || {
            std::thread::sleep(4 * SHORT);
            Instant::now()
        }))
        .await
        .unwrap();
        let released = noted(&NOTES).await;
        assert_eq!(released.len(), 1, "released more than once");
        assert!(
            released[0] >= ended + SHORT,
            "released before the lane had been idle long enough"
        );
    }

    #[tokio::test]
    async fn a_job_sent_as_its_lane_gives_up_waiting_still_runs() {
        let lanes = Lanes::with(Duration::ZERO, STACK, || {});
        for n in 0..2000 {
            assert_eq!(answer(lanes.run(permit(), move || n)).await, Ok(n));
        }
    }

    // Linux refuses a stack larger than the address space when the thread starts.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_lane_that_cannot_start_closes_the_answer_and_frees_the_permit() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let lanes = Lanes::with(HANG, 1 << 60, || {});
        let permits = Arc::new(Semaphore::new(1));
        let taken = Arc::clone(&permits).try_acquire_owned().unwrap();
        let ran = Arc::new(AtomicBool::new(false));
        let answer = lanes.run(taken, {
            let ran = Arc::clone(&ran);
            move || ran.store(true, Ordering::SeqCst)
        });
        assert!(answer.await.is_err());
        assert_eq!(permits.available_permits(), 1);
        assert_eq!(open(&lanes), 0);
        assert!(!ran.load(Ordering::SeqCst), "the job ran somewhere else");
    }
}
