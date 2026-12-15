//! The release notes the manifest lists for an offered release.

use crate::text::{self, Piece};

/// The largest notes file any manifest may list, in bytes.
pub const NOTES_CAP: u64 = 48 * 1024;

/// Where the offered release's notes.json lives, and its exact size and digest.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotesAsset {
    pub(crate) url: String,
    pub(crate) size: u64,
    pub(crate) sha256: String,
}

impl NotesAsset {
    /// Where notes.json downloads from.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Its size in bytes, at most [`NOTES_CAP`].
    pub fn size(&self) -> u64 {
        self.size
    }

    /// Its SHA-256, 64 lowercase hex characters.
    pub fn sha256(&self) -> &str {
        &self.sha256
    }
}

/// The most chars one cleaned notes text may show.
#[allow(dead_code, reason = "unused until the notes parser calls it")]
const TEXT_CAP: usize = 500;

/// `s` made safe to show as one line: CR, LF and tab become spaces, runs of U+0020 collapse,
/// the ends are trimmed, hidden code points become visible tags, and the result is cut to
/// TEXT_CAP chars without splitting a tag.
#[allow(dead_code, reason = "unused until the notes parser calls it")]
pub(crate) fn clean(s: &str) -> String {
    // Spacing is folded on the source first, since CR would otherwise be tagged as hidden.
    // Only U+0020 is trimmed, so other separators survive to be tagged.
    let spaced: String = s
        .chars()
        .map(|c| {
            if matches!(c, '\r' | '\n' | '\t') {
                ' '
            } else {
                c
            }
        })
        .collect();
    let folded = spaced
        .split(' ')
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ");

    // Count the shown chars against the cap; a tag goes in whole or the text ends before it.
    let mut out = String::with_capacity(folded.len().min(TEXT_CAP * 4));
    let mut count = 0;
    for piece in text::pieces(&folded) {
        match piece {
            Piece::Text(t) => {
                for c in t.chars() {
                    if count == TEXT_CAP {
                        return out;
                    }
                    out.push(text::shown(c));
                    count += 1;
                }
            }
            Piece::Hidden(c) => {
                let shown = text::tag(c);
                let len = shown.chars().count();
                if count + len > TEXT_CAP {
                    return out;
                }
                out.push_str(&shown);
                count += len;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::clean;

    #[test]
    fn line_breaks_and_tabs_become_single_spaces() {
        assert_eq!(clean("a\n\tb\r\nc"), "a b c");
        assert_eq!(clean("  a    b  "), "a b");
        assert_eq!(clean(" \n\t "), "");
    }

    #[test]
    fn hidden_code_points_are_tagged_not_dropped() {
        assert_eq!(clean("a\u{202E}b"), "a<U+202E>b");
        assert_eq!(clean("a\u{0007}b"), "a<U+0007>b");
        assert_eq!(clean("a\u{200B}b"), "a<U+200B>b");
    }

    // Only CR, LF, tab and U+0020 count as spacing; other separators are hidden and shown.
    #[test]
    fn other_whitespace_is_tagged_not_collapsed() {
        assert_eq!(clean("a\u{2028}b"), "a<U+2028>b");
        assert_eq!(clean("a\u{000B}b"), "a<U+000B>b");
        assert_eq!(clean("a\u{000C}b"), "a<U+000C>b");
        assert_eq!(clean("a\u{0085}b"), "a<U+0085>b");
    }

    #[test]
    fn text_is_cut_to_500_chars() {
        assert_eq!(clean(&"x".repeat(600)), "x".repeat(500));
        assert_eq!(clean(&"é".repeat(600)).chars().count(), 500);
        assert_eq!(clean(&"x".repeat(500)), "x".repeat(500));
    }

    #[test]
    fn a_tag_that_would_cross_the_cap_is_left_out_whole() {
        let s = format!("{}\u{202E}y", "x".repeat(495));
        assert_eq!(clean(&s), "x".repeat(495));
        let fits = format!("{}\u{202E}", "x".repeat(492));
        assert_eq!(clean(&fits), format!("{}<U+202E>", "x".repeat(492)));
    }

    #[test]
    fn the_cap_counts_the_shown_text_not_the_source() {
        let s = "\u{202E}".repeat(100);
        let out = clean(&s);
        assert!(out.chars().count() <= 500, "{}", out.chars().count());
        assert_eq!(out, "<U+202E>".repeat(62));
    }
}
