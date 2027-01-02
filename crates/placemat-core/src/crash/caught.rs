//! The catch that Placemat's own guards use, which the panic hook can tell from a crash.

use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind};

thread_local! {
    /// How many [`caught`] calls this thread is inside of. A count, since they nest.
    static DEPTH: Cell<u32> = const { Cell::new(0) };
}

/// Runs `work` as [`catch_unwind`] does, and marks it for the panic hook, which then neither
/// reports its panic nor waits. Every guard on a thread of the app should use it. One that uses
/// `catch_unwind` alone is no bug, only slower: each of its panics is reported as a crash first
/// and the report taken back later.
pub fn caught<T>(work: impl FnOnce() -> T) -> std::thread::Result<T> {
    DEPTH.set(DEPTH.get() + 1);
    let result = catch_unwind(AssertUnwindSafe(work));
    DEPTH.set(DEPTH.get() - 1);
    result
}

/// Whether [`caught`] would catch a panic of this thread now.
pub fn is_caught() -> bool {
    DEPTH.get() > 0
}

#[cfg(test)]
mod tests {
    use super::{caught, is_caught};

    #[test]
    fn only_the_thread_inside_it_is_caught() {
        assert!(!is_caught(), "before");
        let seen = caught(|| {
            let other = std::thread::spawn(is_caught).join().unwrap();
            (is_caught(), other)
        });
        assert_eq!(seen.unwrap(), (true, false));
        assert!(!is_caught(), "after a return");
    }

    #[test]
    fn a_panic_is_returned_and_ends_only_the_catch_around_it() {
        let outer = caught(|| {
            assert!(caught(|| panic!("a planted panic")).is_err(), "no panic");
            is_caught()
        });
        assert!(outer.unwrap(), "the inner catch ended the outer");
        assert!(!is_caught(), "after both");
        assert!(caught(|| panic!("a planted panic")).is_err(), "no panic");
        assert!(!is_caught(), "after a panic");
    }
}
