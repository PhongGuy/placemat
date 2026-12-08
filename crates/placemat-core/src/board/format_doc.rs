//! FORMAT.md checked against the constants, bounds and word tables the loader uses.

use super::load::{ALIGNS, DASHES, FAMILIES, FILL_STYLES, HEADS, SNIFF_BYTES, load, read_limits};
use super::{LIMITS, LoadError, VERSION};

fn doc() -> String {
    std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/FORMAT.md")).unwrap()
}

fn row(name: &str, value: impl std::fmt::Display) -> String {
    format!("| `{name}` | {value} |")
}

fn words<T>(table: &[(&str, T)]) -> String {
    let quoted: Vec<String> = table.iter().map(|(w, _)| format!("`{w}`")).collect();
    quoted.join(", ")
}

fn assert_rows(rows: &[String]) {
    let doc = doc();
    for row in rows {
        assert!(doc.contains(row.as_str()), "FORMAT.md lacks the row {row}");
    }
}

#[test]
fn the_reference_shows_the_header_this_build_writes() {
    assert!(
        doc().contains(&format!("placemat-board version={VERSION}")),
        "header example"
    );
}

#[test]
fn the_reference_states_every_limit_and_reader_bound() {
    let r = read_limits();
    assert_rows(&[
        row("hard_bytes", LIMITS.hard_bytes),
        row("elements", LIMITS.elements),
        row("points_total", LIMITS.points_total),
        row("points_per_element", LIMITS.points_per_element),
        row("string_bytes_total", LIMITS.string_bytes_total),
        row("string_bytes_each", LIMITS.string_bytes_each),
        row("unknown_bytes_total", LIMITS.unknown_bytes_total),
        row("max_depth", r.max_depth),
        row("max_nodes", r.max_nodes),
        row("max_entries", r.max_entries),
        row("max_string_bytes", r.max_string_bytes),
        row("sniff_bytes", SNIFF_BYTES),
    ]);
}

#[test]
fn the_reference_lists_every_enum_word_in_table_order() {
    assert_rows(&[
        row("dash", words(&DASHES)),
        row("style", words(&FILL_STYLES)),
        row("head", words(&HEADS)),
        row("family", words(&FAMILIES)),
        row("align", words(&ALIGNS)),
    ]);
}

#[test]
fn the_reference_states_the_sniff_rule() {
    let doc = doc();
    for clause in [
        format!(
            "The sniff reads at most the first {SNIFF_BYTES} bytes of the raw file, whatever its total size."
        ),
        "It matches only when the bytes start exactly with `placemat-board version=` followed by 1 to 9 ASCII digits and then one of: space, tab, `\\r`, `\\n` or `;`.".to_owned(),
        "End of file is not a terminator".to_owned(),
    ] {
        assert!(doc.contains(&clause), "FORMAT.md lacks {clause:?}");
    }
}

#[test]
fn four_nested_blocks_load_and_a_fifth_is_refused() {
    let nest = |blocks: usize| {
        let mut text = format!("placemat-board version={VERSION}\n\n");
        text.push_str(&"w {\n".repeat(blocks));
        text.push_str("x 1\n");
        text.push_str(&"}\n".repeat(blocks));
        text
    };
    assert_eq!(read_limits().max_depth, 4, "the frozen depth bound");
    assert!(load(nest(4).as_bytes()).is_ok(), "four blocks load");
    assert!(
        matches!(load(nest(5).as_bytes()), Err(LoadError::Syntax { .. })),
        "a fifth block is refused"
    );
}
