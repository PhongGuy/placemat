//! The text rule: a board is UTF-8 free of the code points the KDL reader refuses.

/// The offset of the first byte that is not valid UTF-8 or starts a banned code point,
/// where a byte-order mark at offset 0 is allowed.
pub(crate) fn first_bad_byte(bytes: &[u8]) -> Option<usize> {
    let (text, invalid_at) = match std::str::from_utf8(bytes) {
        Ok(text) => (text, None),
        Err(error) => {
            let valid = error.valid_up_to();
            // The valid prefix always re-reads; if it ever did not, scanning nothing still
            // reports the invalid byte rather than passing the board.
            let prefix = bytes.get(..valid).and_then(|p| std::str::from_utf8(p).ok());
            (prefix.unwrap_or(""), Some(valid))
        }
    };
    text.char_indices()
        .find(|&(at, ch)| banned(ch) && !(at == 0 && ch == '\u{FEFF}'))
        .map(|(at, _)| at)
        .or(invalid_at)
}

/// The KDL lexer's banned set, kept in step with `placemat-core`'s reader.
fn banned(ch: char) -> bool {
    matches!(ch, '\u{0}'..='\u{8}' | '\u{E}'..='\u{1F}' | '\u{7F}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}')
}
