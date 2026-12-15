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
    // Pieces judges the raw string, so a selector after a line break stays stray. Spacing is
    // folded during the walk: a pending space is written only before the next shown unit,
    // which trims both ends and collapses runs, and the cap counts that space with the unit.
    let mut out = String::new();
    let mut count = 0;
    let mut pending = false;
    let mut put = |unit: &str, len: usize, pending: &mut bool| -> bool {
        let space = usize::from(*pending && count > 0);
        if count + space + len > TEXT_CAP {
            return false;
        }
        if space == 1 {
            out.push(' ');
        }
        out.push_str(unit);
        count += space + len;
        *pending = false;
        true
    };
    // Leading spacing is dropped before judging, so a selector it precedes is judged stray.
    let s = s.trim_start_matches([' ', '\n', '\t', '\r']);
    for piece in text::pieces(s) {
        match piece {
            Piece::Text(t) => {
                for c in t.chars() {
                    if matches!(c, ' ' | '\n' | '\t') {
                        pending = true;
                    } else if !put(text::shown(c).encode_utf8(&mut [0; 4]), 1, &mut pending) {
                        return out;
                    }
                }
            }
            Piece::Hidden('\r') => pending = true,
            Piece::Hidden(c) => {
                let tag = text::tag(c);
                if !put(&tag, tag.chars().count(), &mut pending) {
                    return out;
                }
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

    // A selector straight after a line break or tab is stray, as the viewer judges it.
    #[test]
    fn a_selector_after_a_line_break_or_tab_is_still_tagged() {
        assert_eq!(clean("a\n\u{FE0F}b"), "a <U+FE0F>b");
        assert_eq!(clean("a\t\u{FE0F}b"), "a <U+FE0F>b");
        assert_eq!(clean("a\r\n\u{FE0F}b"), "a <U+FE0F>b");
    }

    // Trimmed leading spacing must not make a selector look attached to it.
    #[test]
    fn a_selector_at_the_start_is_tagged() {
        assert_eq!(clean(" \u{FE0F}b"), "<U+FE0F>b");
        assert_eq!(clean("\n\u{FE0F}b"), "<U+FE0F>b");
        assert_eq!(clean("\t\u{FE0F}b"), "<U+FE0F>b");
    }

    #[test]
    fn a_cut_after_a_space_leaves_no_trailing_space() {
        assert_eq!(clean(&format!("{} y", "x".repeat(499))), "x".repeat(499));
        let s = format!("{} \u{202E}", "x".repeat(495));
        assert_eq!(clean(&s), "x".repeat(495));
    }
}
