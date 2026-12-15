//! Words that mix scripts with lookalike letters, such as a Cyrillic `а` inside a Latin word:
//! UTS #39 restriction levels judged word by word, so a label may hold many scripts in turn.

use std::ops::Range;

use unicode_script::{Script, ScriptExtension, UnicodeScript};
use unicode_security::mixed_script::AugmentedScriptSet;

/// The byte ranges of the words in `s` that mix scripts worse than UTS #39's Moderately
/// Restrictive level allows: Latin with Cyrillic or Greek, Cyrillic with Greek, two non-Latin
/// scripts, or Latin with a script outside the recommended set. Latin with Han, Kana or Hangul
/// and Latin with one other recommended script stay quiet.
///
/// A word is a maximal run of letters, digits and marks: whitespace, punctuation and symbols
/// belonging to no script end it, and combining marks never do. Each char counts by its
/// Script_Extensions, and Common and Inherited chars count for nothing. Unlike the identifier
/// check in UTS #39, chars outside the identifier profile (emoji, symbols, obsolete letters)
/// are not themselves a finding.
pub fn lookalike_words(s: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    // Pure ASCII is one script, so the common case never walks the words.
    let rest = if s.is_ascii() { "" } else { s };
    Words {
        s: rest,
        chars: rest.char_indices(),
        latin: ScriptExtension::from(Script::Latin).into(),
    }
}

/// The full names of the scripts the flagged words of `s` use, such as `["Latin", "Cyrillic"]`,
/// each once in reading order; empty when no word is flagged.
pub fn lookalike_scripts(s: &str) -> Vec<&'static str> {
    let mut names: Vec<&'static str> = Vec::new();
    for r in lookalike_words(s) {
        for c in s.get(r).unwrap_or_default().chars() {
            let script = c.script();
            if matches!(script, Script::Common | Script::Inherited | Script::Unknown) {
                continue;
            }
            let name = script.full_name();
            if !names.contains(&name) {
                names.push(name);
            }
        }
    }
    names
}

/// The one script of a letter in the Latin, Greek and Cyrillic blocks whose Script_Extensions
/// is that script alone, without the table lookup; None for anything else.
pub(super) fn common_letter_script(c: char) -> Option<Script> {
    match c {
        '\u{C0}'..='\u{24F}' if c.is_alphabetic() => Some(Script::Latin),
        '\u{391}'..='\u{3C9}' if c.is_alphabetic() => Some(Script::Greek),
        '\u{400}'..='\u{481}' => Some(Script::Cyrillic),
        _ => None,
    }
}

/// One word's resolved script sets while it is being read.
struct Word {
    /// The byte offset where the word starts.
    start: usize,
    /// Whether any char so far is outside ASCII; an all-ASCII word is Latin alone.
    wide: bool,
    /// The resolved set over every char.
    all: AugmentedScriptSet,
    /// The resolved set over every char whose Script_Extensions lack Latin.
    non_latin: AugmentedScriptSet,
}

impl Word {
    /// An empty word starting at byte `start`.
    fn new(start: usize) -> Word {
        Word {
            start,
            wide: false,
            all: AugmentedScriptSet::default(),
            non_latin: AugmentedScriptSet::default(),
        }
    }

    /// UTS #39's restriction level test, minus its identifier-profile step: true when the
    /// word is worse than Moderately Restrictive.
    fn mixes_lookalikes(&self) -> bool {
        let n = &self.non_latin;
        if !self.wide || !self.all.is_empty() || n.hanb || n.jpan || n.kore {
            return false;
        }
        let mut rest = n.base.iter();
        match (rest.next(), rest.next()) {
            (Some(other), None) => {
                !other.is_recommended() || matches!(other, Script::Cyrillic | Script::Greek)
            }
            _ => true,
        }
    }
}

/// The scanner behind [`lookalike_words`]: one pass that cuts words and resolves their
/// scripts together, so each char's Script_Extensions is looked up once.
struct Words<'a> {
    /// The string being scanned; empty when it is all ASCII.
    s: &'a str,
    /// The chars not yet read.
    chars: std::str::CharIndices<'a>,
    /// The set of a Latin letter, which every ASCII letter shares.
    latin: AugmentedScriptSet,
}

impl Iterator for Words<'_> {
    type Item = Range<usize>;

    // A word ends at a char of no script that is neither a letter nor a digit, or at the end;
    // it is yielded only when it mixes lookalike scripts.
    fn next(&mut self) -> Option<Range<usize>> {
        let mut word: Option<Word> = None;
        loop {
            let Some((i, c)) = self.chars.next() else {
                let w = word?;
                return w.mixes_lookalikes().then_some(w.start..self.s.len());
            };
            let set = if c.is_ascii() {
                if !c.is_ascii_alphanumeric() {
                    None
                } else if c.is_ascii_alphabetic() {
                    Some(self.latin)
                } else {
                    Some(AugmentedScriptSet::default())
                }
            } else if let Some(script) = common_letter_script(c) {
                Some(ScriptExtension::from(script).into())
            } else if c.is_alphanumeric() || !matches!(c.script(), Script::Common | Script::Unknown)
            {
                Some(AugmentedScriptSet::for_char(c))
            } else {
                None
            };
            if let Some(set) = set {
                let w = word.get_or_insert_with(|| Word::new(i));
                w.wide |= !c.is_ascii();
                w.all.intersect_with(set);
                if !set.base.contains_script(Script::Latin) {
                    w.non_latin.intersect_with(set);
                }
            } else if let Some(w) = word.take()
                && w.mixes_lookalikes()
            {
                return Some(w.start..i);
            }
        }
    }
}
