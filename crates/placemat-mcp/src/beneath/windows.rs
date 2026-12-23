//! Opening beneath a handle on the root on Windows.

mod nt;

#[cfg(test)]
pub(crate) use nt::fixture;
