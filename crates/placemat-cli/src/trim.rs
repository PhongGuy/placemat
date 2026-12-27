//! Gives memory glibc has freed but kept back to the system; the only unsafe code in the crate.
#![allow(unsafe_code)]
#![deny(clippy::undocumented_unsafe_blocks)]

/// Returns every whole free page of the heap to the system. Safe to call from any thread, also
/// while others allocate.
pub(crate) fn free_memory() {
    // SAFETY: `malloc_trim` takes no pointer, has no precondition and is MT-Safe.
    // Its answer only says whether any page was returned, which changes nothing here.
    let _ = unsafe { libc::malloc_trim(0) };
}
