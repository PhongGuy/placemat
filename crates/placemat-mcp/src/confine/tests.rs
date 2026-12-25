//! The rules for the names `create_board` makes: every code point against the rule rows
//! written out here, names that must pass and fail, and the `.git` spellings HFS+ folds.

use super::{board_form, component_ok, new_name_ok};
use crate::error::ToolError;

/// Refused wherever they stand: control characters, hidden code points that never attach,
/// tag and ideographic selectors with no flag or ideograph before them, the direction marks.
const ANYWHERE: &[(u32, u32)] = &[
    (0x0000, 0x001F),
    (0x007F, 0x009F),
    (0x00AD, 0x00AD),
    (0x061C, 0x061C),
    (0x115F, 0x1160),
    (0x17B4, 0x17B5),
    (0x180E, 0x180E),
    (0x200B, 0x200B),
    (0x200E, 0x200F),
    (0x2028, 0x202E),
    (0x2060, 0x206F),
    (0x3164, 0x3164),
    (0xFDD0, 0xFDEF),
    (0xFEFF, 0xFEFF),
    (0xFFA0, 0xFFA0),
    (0xFFF0, 0xFFFB),
    (0x1BCA0, 0x1BCA3),
    (0x1D173, 0x1D17A),
    (0xE0000, 0xE0FFF),
];

/// Selectors that attach to the code point before them, so only a first one is stray.
const AT_START: &[(u32, u32)] = &[
    (0x034F, 0x034F),
    (0x180B, 0x180D),
    (0x180F, 0x180F),
    (0xFE00, 0xFE0F),
];

/// The two joiners and Unicode White_Space: refused first or last, allowed between.
const AT_EDGES: &[(u32, u32)] = &[
    (0x0009, 0x000D),
    (0x0020, 0x0020),
    (0x0085, 0x0085),
    (0x00A0, 0x00A0),
    (0x1680, 0x1680),
    (0x2000, 0x200A),
    (0x200C, 0x200D),
    (0x2028, 0x2029),
    (0x202F, 0x202F),
    (0x205F, 0x205F),
    (0x3000, 0x3000),
];

/// The code points HFS+ drops when it compares names, as git's `core.protectHFS` lists them.
const HFS_IGNORED: [char; 16] = [
    '\u{200C}', '\u{200D}', '\u{200E}', '\u{200F}', '\u{202A}', '\u{202B}', '\u{202C}', '\u{202D}',
    '\u{202E}', '\u{206A}', '\u{206B}', '\u{206C}', '\u{206D}', '\u{206E}', '\u{206F}', '\u{FEFF}',
];

fn within(table: &[(u32, u32)], c: u32) -> bool {
    table.iter().any(|&(lo, hi)| (lo..=hi).contains(&c))
}

/// The last two code points of each of the 17 planes.
fn plane_end(c: u32) -> bool {
    (0..=0x10_u32).any(|plane| c == (plane << 16) | 0xFFFE || c == (plane << 16) | 0xFFFF)
}

#[test]
fn every_code_point_is_judged_by_the_rule_rows_at_the_start_middle_and_end() {
    let mut wrong = Vec::new();
    for c in (0..=0x10_FFFF).filter_map(char::from_u32) {
        let u = u32::from(c);
        let anywhere = within(ANYWHERE, u) || plane_end(u);
        let edge = anywhere || within(AT_EDGES, u);
        let start = edge || within(AT_START, u);
        let rows = [
            ("start", format!("{c}ab"), !start),
            ("middle", format!("a{c}b"), !anywhere),
            ("end", format!("ab{c}"), !edge),
        ];
        for (at, name, want) in rows {
            if new_name_ok(&name) != want {
                wrong.push(format!("U+{u:04X} at the {at}: want {want}"));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} wrong: {:?}",
        wrong.len(),
        wrong.iter().take(20).collect::<Vec<_>>()
    );
}

#[test]
fn names_in_any_script_and_joined_emoji_pass() {
    for name in [
        "plans",
        "a b",
        "\u{65E5}\u{672C}\u{8A9E}",
        // Persian with a zero-width non-joiner between two letters.
        "\u{0645}\u{06CC}\u{200C}\u{062E}\u{0648}\u{0627}\u{0647}\u{0645}",
        // A family emoji: three people joined by two zero-width joiners.
        "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}",
        "\u{2764}\u{FE0F}",
        // England's flag: the black flag, five tag letters and the cancel tag.
        "\u{1F3F4}\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}",
        // An ideograph with an ideographic variation selector.
        "\u{845B}\u{E0100}",
    ] {
        assert!(new_name_ok(name), "{}", name.escape_unicode());
    }
}

#[test]
fn names_that_hide_or_reorder_text_are_refused() {
    for name in [
        "\u{200D}a",
        "a\u{200C}",
        " a",
        "a\u{3000}",
        "a\tb",
        "a\nb",
        "\u{FE0F}a",
        "a\u{FE0F}\u{FE0F}",
        "a\u{200B}b",
        "a\u{00AD}b",
        "a\u{202E}b",
        "a\u{2066}b",
        "a\u{200E}b",
        "a\u{061C}b",
        "a\u{FDD0}",
        "a\u{FFFF}",
        "a\u{1FFFE}b",
        "a\u{E0067}b",
        // A flag cut short leaves its tag letters stray.
        "\u{1F3F4}\u{E0067}\u{E0062}",
    ] {
        assert!(!new_name_ok(name), "{}", name.escape_unicode());
    }
}

#[test]
fn a_name_that_passes_starts_and_ends_with_a_character_hfs_compares() {
    let alphabet: Vec<char> = ['.', ' ', 'g', 'i', 't', 'a']
        .into_iter()
        .chain(HFS_IGNORED)
        .collect();
    let mut names = vec![String::new()];
    let mut passed = 0;
    for _ in 0..4 {
        names = names
            .iter()
            .flat_map(|name| alphabet.iter().map(move |c| format!("{name}{c}")))
            .collect();
        for name in names.iter().filter(|n| component_ok(n) && new_name_ok(n)) {
            passed += 1;
            let compared: String = name.chars().filter(|c| !HFS_IGNORED.contains(c)).collect();
            assert_eq!(
                (compared.chars().next(), compared.chars().last()),
                (name.chars().next(), name.chars().last()),
                "{}",
                name.escape_unicode()
            );
        }
    }
    // Four letters may stand first and last and eight characters between: 4 + 16 + 128 + 1024.
    assert_eq!(passed, 1172, "names that passed");
    for c in HFS_IGNORED {
        for name in [format!("{c}.git"), format!("{c}.GIT"), format!(".{c}git")] {
            assert!(
                !(component_ok(&name) && new_name_ok(&name)),
                "{}",
                name.escape_unicode()
            );
        }
    }
}

#[test]
fn a_folder_name_holds_255_bytes_and_a_board_name_241() {
    let file = |bytes: usize| format!("{}.board", "n".repeat(bytes - 6));
    let longest = format!("{}/{}", "f".repeat(255), file(241));
    assert!(
        board_form(&longest).is_ok(),
        "the longest names were refused"
    );
    for path in [
        format!("{}/x.board", "f".repeat(256)),
        file(242),
        format!("ok/{}", file(242)),
        // Bytes, not chars: 128 two-byte letters are 256 bytes.
        format!("{}/x.board", "\u{E9}".repeat(128)),
        format!("{}.board", "\u{E9}".repeat(118)),
        "ok/a\u{200B}b/x.board".to_owned(),
    ] {
        assert!(
            matches!(board_form(&path), Err(ToolError::InvalidPath)),
            "{} bytes passed",
            path.len()
        );
    }
}
