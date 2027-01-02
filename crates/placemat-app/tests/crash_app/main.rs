//! The app in a process of its own that quits or crashes, and what it leaves behind. Runs without
//! the default harness, since macOS runs the app on the main thread only. Any argument that is no
//! option is a filter on the test names.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod child;
mod hook;
mod start;
mod update;
mod window;

/// Each function with its path as its name.
macro_rules! named {
    ($($function:path),* $(,)?) => {
        &[$((stringify!($function), $function)),*]
    };
}

/// What a child can be asked to do.
const SCENES: &[(&str, child::Scene)] = named![
    hook::caught,
    hook::main_crash,
    hook::job_crash,
    hook::cannot_unwind,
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
    update::an_install_at_the_quit_counts_as_a_write,
    window::a_panic_in_drawing_reaches_the_hook,
    window::a_panic_in_an_event_reaches_the_hook,
];

fn main() {
    if child::acted(SCENES) {
        return;
    }
    let filters: Vec<String> = std::env::args()
        .skip(1)
        .filter(|arg| !arg.starts_with('-'))
        .collect();
    let (mut passed, mut failed) = (0, 0);
    for (name, test) in TESTS {
        if !filters.is_empty() && !filters.iter().any(|f| name.contains(f.as_str())) {
            continue;
        }
        // One failure must not hide what the other tests say about this system.
        let ok = std::panic::catch_unwind(test).is_ok();
        println!("test {name} ... {}", if ok { "ok" } else { "FAILED" });
        if ok { passed += 1 } else { failed += 1 }
    }
    let result = if failed == 0 { "ok" } else { "FAILED" };
    println!("\ntest result: {result}. {passed} passed; {failed} failed");
    if failed > 0 {
        std::process::exit(1);
    }
}
