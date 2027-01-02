//! The placemat-app integration suite.
//!
//! Each file beside this one is a module of this single binary, so the
//! suite links once. A new test file must be declared below, or it never runs.
// Test helpers may panic on a broken fixture too; clippy's in-tests exemption covers only
// #[test] functions, not the helpers they call.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod a11y_description;
mod banner_button;
mod clipboard;
mod clipboard_editor;
mod crash_details;
mod crash_off;
mod crash_offer;
mod crash_util;
mod export;
mod faces;
mod frame;
mod glyphs;
mod input;
mod launch_args;
mod layout_direction;
mod lifecycle;
mod notice;
mod open;
mod paint;
mod question;
mod question_drag;
mod question_order;
mod question_util;
mod recovery_banners;
mod recovery_by_hand;
mod recovery_discard;
mod recovery_error;
mod recovery_given_up;
mod recovery_keep_out;
mod recovery_later;
mod recovery_letting_go;
mod recovery_look;
mod recovery_quit;
mod recovery_restore;
mod recovery_text;
mod recovery_timer;
mod recovery_turns;
mod recovery_untitled;
mod recovery_util;
mod refusals;
mod repaint;
mod text_edit;
mod text_session;
mod update_at_quit;
mod update_handoff;
mod update_launch;
mod update_model;
mod update_notes;
mod update_quit;
mod update_text;
mod update_windows;
mod window;

/// The output of a task the test has already run to completion, such as an `open_window`
/// request after `run_until_parked`; panics if it is still pending.
pub fn ready<T: 'static>(task: gpui_kit::Task<T>) -> T {
    use std::future::Future as _;
    let mut task = std::pin::pin!(task);
    match task
        .as_mut()
        .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
    {
        std::task::Poll::Ready(output) => output,
        std::task::Poll::Pending => panic!("the task has not finished; run the executor first"),
    }
}
