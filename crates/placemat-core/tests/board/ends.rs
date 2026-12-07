//! Bound-end qualifiers a newer build writes (`float`, `port`) load, survive and write back in
//! canonical order: x, y, float, port, then other entries in source order.

use placemat_core::board::{LoadError, load, write};

use crate::util::fixture;

fn round(text: &str) -> String {
    write(&load(text.as_bytes()).unwrap().board).unwrap()
}

/// A board of one arrow "e" whose `to` line is `to`, beside a rect "r" it may bind to.
fn with_to(to: &str) -> String {
    format!(
        "placemat-board version=0\n\narrow \"e\" {{\n    from 0 0\n    seed 1\n    {to}\n    head start=none end=arrow\n    stroke \"#1e1e1e\" width=2 roughness=1 dash=solid\n    z \"a2\"\n}}\n\nrect \"r\" {{\n    at 100 0\n    seed 2\n    size 200 100\n    fill none\n    stroke \"#1e1e1e\" width=2 roughness=1 dash=solid\n    z \"a1\"\n}}\n"
    )
}

#[test]
fn the_qualifier_fixture_round_trips_byte_for_byte() {
    let text = fixture("ends/qualifiers.board");
    assert_eq!(round(&text), text);
}

#[test]
fn fixed_float_port_and_both_each_round_trip() {
    for to in [
        "to \"r\" x=0 y=0.5",
        "to \"r\" x=0 y=0.5 float=#true",
        "to \"r\" x=1 y=0.42 port=\"user_id\"",
        "to \"r\" x=1 y=0.42 float=#true port=\"user_id\"",
    ] {
        let text = with_to(to);
        assert_eq!(round(&text), text, "{to}");
    }
}

#[test]
fn qualifiers_in_another_order_are_written_canonically_once() {
    let messy = with_to("to \"r\" x=0 y=0.5 extra=1 port=\"user_id\" other=2 float=#true");
    let want = with_to("to \"r\" x=0 y=0.5 float=#true port=\"user_id\" extra=1 other=2");
    assert_eq!(round(&messy), want);
    assert_eq!(round(&want), want);
}

#[test]
fn quoted_qualifier_keys_take_the_bare_canonical_form() {
    let quoted = with_to("to \"r\" x=0 y=0.5 \"port\"=\"k\" \"float\"=#true");
    assert_eq!(
        round(&quoted),
        with_to("to \"r\" x=0 y=0.5 float=#true port=\"k\"")
    );
}

#[test]
fn a_bound_end_without_x_or_y_stays_refused() {
    for to in [
        "to \"r\" float=#true",
        "to \"r\" x=0 float=#true port=\"p\"",
    ] {
        assert!(
            matches!(load(with_to(to).as_bytes()), Err(LoadError::Invalid { .. })),
            "{to}"
        );
    }
}

#[test]
fn a_hostile_port_is_escaped_on_write() {
    // The KDL escape loads U+202E; the writer must escape it again rather than emit it raw.
    let text = with_to(r#"to "r" x=0 y=0.5 port="a\u{202e}b""#);
    let out = round(&text);
    assert!(out.contains(r#"port="a\u{202e}b""#), "{out}");
    assert!(
        !out.contains('\u{202e}'),
        "a raw bidi control reached the file"
    );
}

#[test]
fn a_raw_bidi_control_in_a_port_is_refused_by_the_reader() {
    let text = with_to("to \"r\" x=0 y=0.5 port=\"a\u{202e}b\"");
    assert!(load(text.as_bytes()).is_err());
}

#[test]
fn a_64_kib_port_loads_and_round_trips() {
    let text = with_to(&format!(
        "to \"r\" x=0 y=0.5 port=\"{}\"",
        "p".repeat(64 << 10)
    ));
    assert_eq!(round(&text), text);
}

#[test]
fn ports_past_the_unknown_budget_are_refused_like_any_unknown_data() {
    let big = "p".repeat(600 << 10);
    let text = with_to(&format!("to \"r\" x=0 y=0.5 port=\"{big}\""))
        .replace("from 0 0", &format!("from 0 0 port=\"{big}\""));
    assert_eq!(
        load(text.as_bytes()),
        Err(LoadError::OverLimit {
            limit: "unknown_bytes_total",
            id: None
        })
    );
}
