//! The frozen first-line rule shared by the board header and the workspace marker.

/// How many bytes after an optional byte-order mark the rule reads.
const WINDOW: usize = 64;
const BOM: &[u8] = b"\xef\xbb\xbf";

/// The version digits as written when `bytes`, after one optional byte-order mark, start with
/// `prefix`, then 1 to 9 ASCII digits, then a space, tab, CR, LF, `;` or the end of the input.
pub(crate) fn version<'a>(bytes: &'a [u8], prefix: &[u8]) -> Option<&'a str> {
    let body = bytes.strip_prefix(BOM).unwrap_or(bytes);
    let head = body.get(..WINDOW).unwrap_or(body);
    let rest = head.strip_prefix(prefix)?;
    let digits = rest.iter().take_while(|b| b.is_ascii_digit()).count();
    let (number, after) = rest.split_at_checked(digits)?;
    // Running off the window is not the end of the file: only a short body may end there.
    let ends = match after.first() {
        Some(b) => matches!(b, b' ' | b'\t' | b'\r' | b'\n' | b';'),
        None => head.len() == body.len(),
    };
    if !(1..=9).contains(&digits) || !ends {
        return None;
    }
    std::str::from_utf8(number).ok()
}
