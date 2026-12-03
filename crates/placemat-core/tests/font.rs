//! The bundled hand font: the bytes the provenance note records, renamed where the family is
//! named, with no kerning or ligatures, covering Latin, Greek and Cyrillic.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeSet;

use placemat_core::font::{Coverage, HAND_FAMILY, HAND_TTF};
use sha2::{Digest, Sha256};
use ttf_parser::Face;
use ttf_parser::opentype_layout::LayoutTable;

const PROVENANCE: &str = include_str!("../../../assets/fonts/hand/PROVENANCE.md");

/// Name IDs that identify the family: family, unique ID, full name, PostScript name,
/// typographic family and subfamily, compatible full, WWS family and subfamily, variations
/// PostScript prefix.
const FAMILY_IDS: [u16; 10] = [1, 3, 4, 6, 16, 17, 18, 21, 22, 25];

fn face() -> Face<'static> {
    Face::parse(HAND_TTF, 0).unwrap()
}

/// Every name record as (name ID, text); a record in a non-Unicode encoding is read as
/// Latin-1, which is enough to find an ASCII family name in it.
fn names(f: &Face<'_>) -> Vec<(u16, String)> {
    f.names()
        .into_iter()
        .map(|n| {
            let text = n
                .to_string()
                .unwrap_or_else(|| n.name.iter().map(|&b| char::from(b)).collect());
            (n.name_id, text)
        })
        .collect()
}

fn tags(t: Option<LayoutTable<'_>>) -> BTreeSet<String> {
    t.map(|t| t.features.into_iter().map(|f| f.tag.to_string()).collect())
        .unwrap_or_default()
}

#[test]
fn the_bundled_bytes_are_the_ones_the_provenance_note_records() {
    let recorded: Vec<&str> = PROVENANCE
        .lines()
        .filter_map(|l| l.strip_prefix("Result SHA-256: "))
        .map(str::trim)
        .collect();
    assert_eq!(
        recorded.len(),
        1,
        "one `Result SHA-256:` line: {recorded:?}"
    );
    assert_eq!(hex::encode(Sha256::digest(HAND_TTF)), recorded[0]);
}

#[test]
fn kerning_and_ligatures_are_gone_and_the_mark_features_stay() {
    let f = face();
    let gpos = tags(f.tables().gpos);
    let gsub = tags(f.tables().gsub);
    assert!(!gpos.contains("kern"), "GPOS kern: {gpos:?}");
    assert!(!gsub.contains("liga"), "GSUB liga: {gsub:?}");
    assert!(f.tables().kern.is_none(), "no legacy kern table");
    let all: Vec<&str> = gpos.iter().chain(&gsub).map(String::as_str).collect();
    let all: BTreeSet<&str> = all.into_iter().collect();
    assert_eq!(
        all,
        BTreeSet::from(["locl", "mark", "mkmk", "ordn", "zero"])
    );
}

#[test]
fn the_family_is_renamed_wherever_it_is_named() {
    let names = names(&face());
    for (id, text) in &names {
        if FAMILY_IDS.contains(id) {
            assert!(!text.contains("Excalifont"), "name ID {id}: {text}");
        }
    }
    let of = |want: u16| -> Vec<&str> {
        names
            .iter()
            .filter(|(id, _)| *id == want)
            .map(|(_, t)| t.as_str())
            .collect()
    };
    assert!(
        !of(1).is_empty() && of(1).iter().all(|t| *t == HAND_FAMILY),
        "{:?}",
        of(1)
    );
    assert!(of(16).iter().all(|t| *t == HAND_FAMILY), "{:?}", of(16));
    assert!(
        !of(6).is_empty() && of(6).iter().all(|t| *t == "PlacematHand-Regular"),
        "{:?}",
        of(6)
    );
}

#[test]
fn the_copyright_stays_and_the_description_credits_the_sources() {
    let names = names(&face());
    let has = |want: u16, needle: &str| {
        names
            .iter()
            .any(|(id, t)| *id == want && t.contains(needle))
    };
    assert!(
        names.iter().any(|(id, t)| *id == 0 && !t.is_empty()),
        "a copyright record"
    );
    assert!(
        has(10, "Excalifont") && has(10, "Virgil"),
        "the description credits both fonts"
    );
}

#[test]
fn every_subset_is_merged_in() {
    let f = face();
    for c in ['A', 'z', '0', 'é', 'ß', 'λ', 'Ж', 'я', '€'] {
        assert!(f.glyph_index(c).is_some(), "no glyph for {c:?}");
    }
}

#[test]
fn the_cmap_says_which_chars_the_hand_font_has_a_glyph_for() {
    let hand = Coverage::new(HAND_TTF);
    assert!(hand.covers('a'));
    assert!(hand.covers('\u{416}'), "Cyrillic Zhe");
    assert!(!hand.covers('\u{3A9}'), "Greek Omega");
    assert!(!hand.covers('\u{6F22}'), "a CJK ideograph");
}

#[test]
fn a_font_that_does_not_parse_leaves_every_char_to_the_platform() {
    let broken = Coverage::new(b"not a font");
    assert!(broken.covers('a'));
    assert!(broken.covers('\u{3A9}'));
}
