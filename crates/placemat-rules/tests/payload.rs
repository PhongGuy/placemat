//! The encoded-payload heuristic: a data URI or one long mixed-case run, nothing narrower.

use potluck_kind::Code;

use crate::common::{assert_passes, verdicts};

const HEAD: &str = "placemat-board version=1\n\ntext \"t\" {\n    label \"";

/// A board whose one label is `label`.
fn board(label: &str) -> String {
    format!("{HEAD}{label}\"\n}}\n")
}

/// `n` bytes cycling upper case, lower case and a digit.
fn mixed(n: usize) -> String {
    "aB3".chars().cycle().take(n).collect()
}

fn payload(at: usize) -> (Code, &'static str, Option<String>) {
    (Code::SecretValue, "encoded_payload", Some(at.to_string()))
}

#[test]
fn a_mixed_run_of_1024_is_flagged_at_its_start_and_1023_is_not() {
    assert_eq!(
        verdicts(board(&mixed(1024)).as_bytes()),
        [payload(HEAD.len())]
    );
    assert_passes(board(&mixed(1023)).as_bytes());
    let late = format!("{}B3", "a".repeat(1022));
    assert_eq!(verdicts(board(&late).as_bytes()), [payload(HEAD.len())]);
}

#[test]
fn the_whole_alphabet_counts_toward_a_run() {
    let run: String = "aB3+/=-_".chars().cycle().take(1024).collect();
    assert_eq!(verdicts(board(&run).as_bytes()), [payload(HEAD.len())]);
}

#[test]
fn a_run_ending_at_the_end_of_input_is_flagged() {
    let text = format!("{HEAD}{}", mixed(1024));
    assert_eq!(verdicts(text.as_bytes()), [payload(HEAD.len())]);
}

#[test]
fn a_run_missing_a_class_or_broken_by_another_byte_passes() {
    for label in [
        "a1".repeat(2048),
        "A1".repeat(2048),
        "aB".repeat(2048),
        "0123456789abcdef".repeat(256),
        format!("{} {}", mixed(600), mixed(600)),
        format!("{}.{}", mixed(600), mixed(600)),
        format!("{}:{}", mixed(600), mixed(600)),
        format!("https://example.com/a?{}&{}", mixed(600), mixed(600)),
        (0..60).map(|_| mixed(76)).collect::<Vec<_>>().join("\n"),
    ] {
        assert_passes(board(&label).as_bytes());
    }
}

#[test]
fn the_first_qualifying_run_is_reported() {
    let label = format!("{} {}", mixed(10), mixed(1024));
    assert_eq!(
        verdicts(board(&label).as_bytes()),
        [payload(HEAD.len() + 11)]
    );
}

#[test]
fn a_data_uri_is_flagged_in_any_case() {
    for marker in [";base64,", ";BASE64,", ";Base64,"] {
        let label = format!("data:image/png{marker}iVBORw0K");
        assert_eq!(
            verdicts(board(&label).as_bytes()),
            [payload(HEAD.len() + 14)],
            "{marker}"
        );
    }
    for near in [";base64", "base64,", "; base64,", ";base-64,", ";base64 ,"] {
        assert_passes(board(&format!("data:x{near}")).as_bytes());
    }
}

#[test]
fn the_lower_offset_of_a_uri_and_a_run_wins() {
    let uri_first = format!("data:image/png;base64,{}", mixed(2000));
    assert_eq!(
        verdicts(board(&uri_first).as_bytes()),
        [payload(HEAD.len() + 14)]
    );
    let run_first = format!("{} x;BASE64,", mixed(1024));
    assert_eq!(
        verdicts(board(&run_first).as_bytes()),
        [payload(HEAD.len())]
    );
}

#[test]
fn a_payload_is_reported_beside_a_header_or_version_finding() {
    assert_eq!(
        verdicts(b"plan\n;base64,"),
        [(Code::FormatUnsupported, "board_header", None), payload(5)]
    );
    let newer = format!("placemat-board version=2\n{}", mixed(1024));
    assert_eq!(
        verdicts(newer.as_bytes()),
        [
            (
                Code::FormatUnsupported,
                "board_version",
                Some("2".to_owned())
            ),
            payload(25)
        ]
    );
}
