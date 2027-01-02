//! The app in a process of its own that quits or crashes, and what it leaves behind. Runs without
//! the default harness, since macOS runs the app on the main thread only. Any argument that is no
//! option is a filter on the test names.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod child;
mod endings;
mod hook;
mod start;
mod update;
mod window;

/// Each function with its path as its name.
macro_rules! named {
    ($($(#[$only:meta])* $function:path),* $(,)?) => {
        &[$($(#[$only])* (stringify!($function), $function)),*]
    };
}

/// What a child can be asked to do.
const SCENES: &[(&str, child::Scene)] = named![
    endings::stuck,
    endings::two_crashes,
    endings::second_panic,
    endings::with_a_copy,
    endings::with_a_copy_queued,
    hook::caught,
    hook::main_crash,
    hook::job_crash,
    hook::cannot_unwind,
    hook::survived,
    #[cfg(unix)]
    hook::survived_while_stuck,
    hook::survived_and_quit,
    hook::six_and_a_crash,
    hook::drawing,
    hook::event,
    start::quits,
    start::main_panics,
    start::job_panics,
    update::quits_twice,
    window::drawing,
    window::event,
];

const TESTS: &[(&str, fn())] = named![
    start::the_headless_app_starts_and_quits_by_itself,
    start::a_main_thread_panic_ends_the_app,
    start::an_awaited_jobs_panic_ends_the_app,
    hook::a_panic_that_core_catches_costs_no_report_and_no_wait,
    hook::a_main_thread_crash_is_reported_and_waits_for_the_writes,
    hook::an_awaited_jobs_crash_is_reported_and_named,
    hook::a_crash_names_the_panic_and_not_stds_own_line,
    hook::a_quit_right_after_a_survived_panic_takes_its_report_back,
    hook::the_sixth_panic_in_a_row_is_written_only_if_it_is_a_crash,
    endings::a_write_that_never_ends_costs_one_wait_and_no_more,
    endings::two_crashes_at_once_are_both_told_and_neither_cuts_the_wait,
    endings::a_second_panic_while_unwinding_leaves_a_report,
    endings::no_report_is_written_while_off_or_without_a_folder,
    endings::an_unsaved_board_outlives_the_crash_and_is_not_in_the_report,
    endings::a_copy_still_queued_at_the_crash_is_made,
    update::an_install_at_the_quit_counts_as_a_write,
    window::a_panic_in_drawing_reaches_the_hook,
    window::a_panic_in_an_event_reaches_the_hook,
];

/// Tests that mostly wait. They run beside each other and beside the rest.
const WAITING: &[(&str, fn())] = named![
    hook::a_report_is_taken_back_when_the_app_lives_on,
    #[cfg(unix)]
    hook::a_report_that_cannot_be_removed_at_first_is_taken_back_soon_after,
    hook::a_crash_in_a_window_leaves_a_report_and_a_survived_one_none,
];

fn main() {
    if child::acted(SCENES) {
        return;
    }
    let filters: Vec<String> = std::env::args()
        .skip(1)
        .filter(|arg| !arg.starts_with('-'))
        .collect();
    let wanted = |name: &str| filters.is_empty() || filters.iter().any(|f| name.contains(f));
    let waiting: Vec<_> = WAITING
        .iter()
        .filter(|(name, _)| wanted(name))
        .map(|&(name, test)| (name, std::thread::spawn(test)))
        .collect();
    let (mut passed, mut failed) = (0, 0);
    let mut say = |name: &str, ok: bool| {
        println!("test {name} ... {}", if ok { "ok" } else { "FAILED" });
        if ok { passed += 1 } else { failed += 1 }
    };
    for (name, test) in TESTS.iter().filter(|(name, _)| wanted(name)) {
        // One failure must not hide what the other tests say about this system.
        say(name, std::panic::catch_unwind(test).is_ok());
    }
    for (name, test) in waiting {
        say(name, test.join().is_ok());
    }
    let result = if failed == 0 { "ok" } else { "FAILED" };
    println!("\ntest result: {result}. {passed} passed; {failed} failed");
    if failed > 0 {
        std::process::exit(1);
    }
}
