//! Malformed, truncated and random input never panics, and every finding is well formed.

use placemat_rules::{MAX_BOARD_BYTES, RULE_SET};
use potluck_kind::{Blob, Change, Role};

const RULES: [&str; 5] = [
    "board_too_large",
    "board_not_text",
    "board_header",
    "board_version",
    "encoded_payload",
];

const PIECES: [&[u8]; 14] = [
    b"placemat-board version=",
    b"placemat-workspace version=",
    b"\xef\xbb\xbf",
    b"1",
    b"999999999",
    b"0",
    b" ",
    b"\n",
    b";",
    b";base64,",
    b"aB3+/=-_",
    b"\xff",
    b"\xc3",
    "\u{202e}".as_bytes(),
];

/// A deterministic xorshift stream, so a failure reproduces.
struct Stream(u64);

impl Stream {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// The rule names found for `bytes`, after checking each finding's name, path and detail and
/// that `detect_format` answers digits or nothing.
fn judge(bytes: &[u8]) -> Vec<&'static str> {
    let path = "b.board";
    if let Some(format) = RULE_SET.detect_format(bytes) {
        assert!(format.bytes().all(|b| b.is_ascii_digit()), "{format:?}");
    }
    RULE_SET
        .check(&Change::history(path, Blob::Bytes(bytes), Role::Write))
        .iter()
        .map(|f| {
            let rule = f.rule();
            assert!(RULES.contains(&rule), "unknown rule {rule}");
            assert!(
                !rule.is_empty()
                    && rule
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'),
                "{rule}"
            );
            assert_eq!(f.path(), path);
            if let Some(detail) = f.detail() {
                assert!(
                    !detail.is_empty() && detail.bytes().all(|b| b.is_ascii_digit()),
                    "{rule} detail {detail:?}"
                );
            }
            rule
        })
        .collect()
}

#[test]
fn every_rule_is_reachable_and_well_named() {
    let mut big = b"placemat-board version=1\n".to_vec();
    big.resize(MAX_BOARD_BYTES + 1, b'\n');
    let samples: &[&[u8]] = &[
        &big,
        b"\xff",
        b"plan\n",
        b"placemat-board version=2\n",
        b"placemat-board version=1\n;base64,",
    ];
    let mut seen: Vec<&str> = samples.iter().flat_map(|s| judge(s)).collect();
    seen.sort_unstable();
    seen.dedup();
    let mut want = RULES.to_vec();
    want.sort_unstable();
    assert_eq!(seen, want);
}

#[test]
fn every_truncation_of_a_busy_board_never_panics() {
    let busy = format!(
        "\u{feff}placemat-board version=1 shiny=#true;\nx \"é🎉\u{202e}\" data:a;base64,{}\n",
        "aB3".repeat(400)
    );
    let bytes = busy.as_bytes();
    for cut in 0..=bytes.len() {
        judge(&bytes[..cut]);
        judge(&bytes[cut..]);
    }
}

#[test]
fn runs_around_the_threshold_flag_only_from_1024() {
    for len in 1020..=1028 {
        let run: String = "aB3".chars().cycle().take(len).collect();
        for text in [run.clone(), format!("x {run}"), format!("{run} x")] {
            let flagged = judge(text.as_bytes()).contains(&"encoded_payload");
            assert_eq!(flagged, len >= 1024, "run of {len}");
        }
    }
}

#[test]
fn random_input_never_panics() {
    let mut rng = Stream(0x9e37_79b9_7f4a_7c15);
    for _ in 0..3000 {
        let mut bytes = Vec::new();
        for _ in 0..rng.below(40) {
            if rng.below(4) == 0 {
                bytes.push(rng.next().to_le_bytes()[0]);
            } else {
                bytes.extend_from_slice(PIECES[rng.below(PIECES.len())]);
            }
        }
        judge(&bytes);
    }
}
