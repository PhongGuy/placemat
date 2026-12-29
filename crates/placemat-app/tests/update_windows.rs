use std::ffi::OsStr;

use placemat_app::updates::{OtherWindows, SystemWindows, Windows as _, others_in};

fn look(listing: &[(u32, &str)]) -> OtherWindows {
    let listing = listing.iter().map(|(pid, name)| (*pid, OsStr::new(*name)));
    others_in(listing, 7, "placemat-app.exe")
}

#[test]
fn only_another_process_of_the_same_name_counts() {
    assert_eq!(
        look(&[(7, "placemat-app.exe"), (8, "placemat.exe")]),
        OtherWindows::None
    );
    assert_eq!(
        look(&[(7, "placemat-app.exe"), (8, "placemat-app.exe")]),
        OtherWindows::Some
    );
    assert_eq!(
        look(&[(8, "Placemat-App.EXE"), (7, "placemat-app.exe")]),
        OtherWindows::Some
    );
}

#[test]
fn a_listing_without_this_process_is_not_trusted() {
    assert_eq!(look(&[]), OtherWindows::Unknown);
    assert_eq!(look(&[(8, "placemat-app.exe")]), OtherWindows::Unknown);
}

#[cfg(not(windows))]
#[test]
fn other_systems_have_nothing_to_wait_for() {
    assert_eq!(SystemWindows.others(), OtherWindows::None);
}

// A copy of ping under a name of its own stands in for a window: a real program in the real list.
#[cfg(windows)]
#[test]
fn a_running_program_is_found_by_its_name_until_it_ends() {
    use placemat_app::updates::others_named;
    let _ = SystemWindows.others();
    let dir = tempfile::tempdir().unwrap();
    let name = format!("placemat-standin-{}.exe", std::process::id());
    let copy = dir.path().join(&name);
    let system = std::env::var_os("SystemRoot").unwrap();
    std::fs::copy(
        std::path::Path::new(&system).join("System32/PING.EXE"),
        &copy,
    )
    .unwrap();
    assert_eq!(others_named(&name), OtherWindows::None);
    let mut child = std::process::Command::new(&copy)
        .args(["-n", "60", "127.0.0.1"])
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    // The look runs on a click, so its best of three must stay under what a click may take.
    let mut best = std::time::Duration::MAX;
    let mut found = Vec::new();
    for _ in 0..3 {
        let from = std::time::Instant::now();
        found.push(others_named(&name));
        best = best.min(from.elapsed());
    }
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!(found, [OtherWindows::Some; 3]);
    // Windows may list a program for a moment after its end was reported.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while others_named(&name) != OtherWindows::None {
        assert!(
            std::time::Instant::now() < deadline,
            "still found after it ended"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(
        best < std::time::Duration::from_millis(100),
        "one look took {best:?}"
    );
}
