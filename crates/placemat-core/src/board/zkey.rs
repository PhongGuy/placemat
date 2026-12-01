//! Paint-order keys and their order.

use std::cmp::Ordering;

/// Longest valid key, in characters.
const MAX_LEN: usize = 64;

/// The base62 digits in ascending value, the only characters a key may hold.
pub(crate) const BASE62: &[u8; 62] =
    b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

/// A paint-order key: 1 to 64 base62 characters, not ending in `0`, compared by bytes. A key
/// loaded malformed is held as the empty key, written `z ""`, and sorts after every valid key.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct ZKey(String);

impl ZKey {
    /// The key spelled `s`, or `None` when `s` is not 1 to 64 base62 characters or ends in `0`.
    pub fn new(s: &str) -> Option<Self> {
        let valid = (1..=MAX_LEN).contains(&s.len())
            && s.bytes().all(|b| BASE62.contains(&b))
            && !s.ends_with('0');
        valid.then(|| Self(s.to_owned()))
    }

    /// The malformed placeholder a load puts in place of an unreadable key.
    pub(crate) fn empty() -> Self {
        Self(String::new())
    }

    /// The key's text; empty for a key loaded malformed.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether this is a well-formed key rather than the malformed placeholder.
    pub fn is_valid(&self) -> bool {
        !self.0.is_empty()
    }

    /// `a1`, the key of the first element on an empty board.
    pub fn first() -> ZKey {
        Self("a1".to_owned())
    }

    /// The next whole key after `self`: counts up its head and digits, dropping anything after
    /// them; past the last `z` key it appends `1` to the whole key, `None` when that is over 64
    /// characters. A key below the heads (or the malformed key) is followed by [`ZKey::first`].
    pub fn after(&self) -> Option<ZKey> {
        let bytes = self.0.as_bytes();
        let Some(&head) = bytes.first().filter(|h| h.is_ascii_lowercase()) else {
            return Some(Self::first());
        };
        // Read the head's digit count, padding a short key with zeros, then count up and skip
        // any value ending in 0, which would be an invalid key.
        let n = usize::from(head - b'a') + 1;
        let mut digits: Vec<u8> = bytes[1..].iter().take(n).copied().collect();
        digits.resize(n, b'0');
        loop {
            if !increment(&mut digits) {
                // The head's digits are exhausted: `z` has no next head, so it grows by
                // appending; any other head moves to the next with its smallest valid digits.
                if head == b'z' {
                    return Self::new(&format!("{}1", self.0));
                }
                let mut next = vec![head + 1];
                next.extend(std::iter::repeat_n(b'0', n));
                next.push(b'1');
                return Self::new(std::str::from_utf8(&next).ok()?);
            }
            if digits.last() != Some(&b'0') {
                break;
            }
        }
        let mut out = vec![head];
        out.extend(digits);
        Self::new(std::str::from_utf8(&out).ok()?)
    }
}

/// Adds one to base62 `digits` in place; false when it overflows.
fn increment(digits: &mut [u8]) -> bool {
    for d in digits.iter_mut().rev() {
        let i = BASE62.iter().position(|b| b == d).unwrap_or(0);
        if i + 1 < BASE62.len() {
            *d = BASE62[i + 1];
            return true;
        }
        *d = BASE62[0];
    }
    false
}

// Valid keys order by their bytes; the malformed key goes last so it never paints under a
// well-formed one. Comparing the flag first keeps the order consistent with `Eq`.
impl Ord for ZKey {
    fn cmp(&self, other: &Self) -> Ordering {
        (!self.is_valid(), self.0.as_bytes()).cmp(&(!other.is_valid(), other.0.as_bytes()))
    }
}

impl PartialOrd for ZKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
