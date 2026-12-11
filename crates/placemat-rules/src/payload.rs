//! The encoded-payload rule: a board should not smuggle a file as a data URI or a long
//! base64 run. The check is best-effort and judged from structure alone.

/// The shortest run of base64-alphabet bytes that counts as a payload.
const MIN_RUN: usize = 1024;

/// The data URI marker, matched ASCII case-insensitively.
const DATA_URI: &[u8] = b";base64,";

/// The lower of the first data URI marker's offset and the start of the first qualifying run.
pub(crate) fn first(bytes: &[u8]) -> Option<usize> {
    let uri = bytes
        .windows(DATA_URI.len())
        .position(|w| w.eq_ignore_ascii_case(DATA_URI));
    // `Option::min` ranks `None` lowest, so only two hits are compared.
    match (uri, first_run(bytes)) {
        (Some(uri), Some(run)) => Some(uri.min(run)),
        (uri, run) => uri.or(run),
    }
}

/// The start of the first maximal run of at least `MIN_RUN` alphabet bytes holding an
/// upper-case letter, a lower-case letter and a digit, which hex, words and numbers lack.
fn first_run(bytes: &[u8]) -> Option<usize> {
    let mut start = 0;
    let (mut upper, mut lower, mut digit) = (false, false, false);
    // A byte outside the alphabet, or the end of input, closes the run and judges it.
    for (at, &b) in bytes.iter().chain(std::iter::once(&b' ')).enumerate() {
        if alphabet(b) {
            upper |= b.is_ascii_uppercase();
            lower |= b.is_ascii_lowercase();
            digit |= b.is_ascii_digit();
            continue;
        }
        if at - start >= MIN_RUN && upper && lower && digit {
            return Some(start);
        }
        start = at + 1;
        (upper, lower, digit) = (false, false, false);
    }
    None
}

/// Standard and URL-safe base64 symbols, padding included.
fn alphabet(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'-' | b'_')
}
