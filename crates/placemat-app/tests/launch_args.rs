//! The app's side of the command line: the display check, and the shared grammar re-exported.

use std::ffi::OsString;

use placemat_app::launch::{Launch, LaunchError, has_display, parse, usage};

#[test]
fn the_app_reads_its_command_line_with_the_shared_grammar() {
    assert_eq!(
        parse([OsString::from("x.board")]),
        Ok(Launch::Open {
            path: Some("x.board".into())
        })
    );
    assert_eq!(parse([OsString::from("-V")]), Ok(Launch::Version));
    assert_eq!(
        parse([OsString::from("--bogus")]),
        Err(LaunchError::UnknownFlag("--bogus".into()))
    );
    assert!(usage("placemat").starts_with("Usage: placemat [PATH]\n"));
}

#[test]
fn a_display_is_wayland_or_x11_and_never_an_empty_value() {
    let env = |pairs: &'static [(&'static str, &'static str)]| {
        move |v: &str| {
            pairs
                .iter()
                .find(|(k, _)| *k == v)
                .map(|(_, val)| OsString::from(val))
        }
    };
    assert!(has_display(env(&[("WAYLAND_DISPLAY", "wayland-0")])));
    assert!(has_display(env(&[("DISPLAY", ":0")])));
    assert!(!has_display(env(&[("DISPLAY", "")])));
    assert!(!has_display(env(&[])));
}
