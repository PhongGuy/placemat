//! The file writes that the end of the process must wait for.

use std::sync::atomic::{AtomicUsize, Ordering};

static IN_FLIGHT: AtomicUsize = AtomicUsize::new(0);

/// One write that is asked for or under way, counted until this is dropped.
#[derive(Debug)]
#[must_use]
#[non_exhaustive]
pub struct InFlight {
    #[cfg(test)]
    _seen: std::sync::Arc<()>,
}

impl InFlight {
    /// Counts one more.
    pub fn start() -> Self {
        IN_FLIGHT.fetch_add(1, Ordering::SeqCst);
        Self {
            #[cfg(test)]
            _seen: started::new(),
        }
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        IN_FLIGHT.fetch_sub(1, Ordering::SeqCst);
    }
}

/// How many are counted now, in the whole process. Takes no lock.
pub fn in_flight() -> usize {
    IN_FLIGHT.load(Ordering::SeqCst)
}

/// The guards a test's own thread made, since other tests of the process count in `in_flight` too.
#[cfg(test)]
pub(crate) mod started {
    use std::cell::RefCell;
    use std::sync::{Arc, Weak};

    thread_local! {
        static HERE: RefCell<Vec<Weak<()>>> = const { RefCell::new(Vec::new()) };
    }

    pub(super) fn new() -> Arc<()> {
        let seen = Arc::new(());
        HERE.with_borrow_mut(|here| here.push(Arc::downgrade(&seen)));
        seen
    }

    /// How many of this thread's guards are alive, on whatever thread they are now.
    pub(crate) fn alive() -> usize {
        HERE.with_borrow(|here| here.iter().filter(|seen| seen.strong_count() > 0).count())
    }
}

#[cfg(test)]
mod tests {
    use super::{InFlight, in_flight, started};

    #[test]
    fn a_guard_counts_until_it_is_dropped_on_any_thread() {
        let (one, two) = (InFlight::start(), InFlight::start());
        assert!(in_flight() >= 2, "not counted");
        assert_eq!(started::alive(), 2);
        drop(one);
        assert_eq!(started::alive(), 1);
        std::thread::spawn(move || drop(two)).join().unwrap();
        assert_eq!(started::alive(), 0);
    }
}
