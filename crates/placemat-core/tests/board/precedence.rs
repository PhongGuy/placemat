//! Refusal precedence: after the reader's whole-file checks (syntax, `nodes`, `entries`, a string
//! past the reader's bound), the first refusal in file order wins, except the unknown-bytes
//! budget, which is whole-board and checked after every element is read.

use placemat_core::board::{LIMITS, LoadError, load};

use crate::util::id;

const HEAD: &str = "placemat-board version=1\n\n";

/// A rect block named `name`, with a label line when `label` is given.
fn rect(name: &str, label: Option<&str>) -> String {
    let label = label.map_or(String::new(), |l| format!("    label \"{l}\"\n"));
    format!(
        "rect \"{name}\" {{\n    at 0 0\n    seed 1\n    size 1 1\n    fill none\n    stroke \"#000000\" width=1 roughness=0 dash=solid\n{label}    z \"a1\"\n}}\n"
    )
}

/// A freedraw block named `name` holding `n` points.
fn pen(name: &str, n: usize) -> String {
    format!(
        "freedraw \"{name}\" {{\n    at 0 0\n    seed 1\n    points{}\n    stroke \"#000000\" width=1 roughness=0 dash=solid\n    z \"a1\"\n}}\n",
        " 1 1".repeat(n)
    )
}

/// A rect named `zz` whose `at` holds a fraction, which the format refuses.
fn broken() -> String {
    rect("zz", None).replacen("at 0 0", "at 0.5 0", 1)
}

fn err(blocks: &[String]) -> LoadError {
    load(format!("{HEAD}{}", blocks.join("\n")).as_bytes()).unwrap_err()
}

fn over(limit: &'static str, name: Option<&str>) -> LoadError {
    LoadError::OverLimit {
        limit,
        id: name.map(id),
    }
}

/// The id an `Invalid` refusal names, or `None` for any other refusal.
fn invalid_id(e: &LoadError) -> Option<&str> {
    if let LoadError::Invalid { id: Some(i), .. } = e {
        return Some(i.as_str());
    }
    None
}

/// Each per-element and running limit: the blocks that cross it, last block first to cross,
/// and the refusal they earn on their own.
fn cases() -> Vec<(&'static str, Vec<String>, LoadError)> {
    let per = LIMITS.points_per_element;
    let each = "a".repeat(LIMITS.string_bytes_each);
    vec![
        (
            "points_per_element",
            vec![pen("p", per + 1)],
            over("points_per_element", Some("p")),
        ),
        (
            "string_bytes_each",
            vec![rect("s", Some(&"a".repeat(LIMITS.string_bytes_each + 1)))],
            over("string_bytes_each", Some("s")),
        ),
        (
            "points_total",
            (0..LIMITS.points_total / per)
                .map(|i| pen(&format!("f{i}"), per))
                .chain([pen("g", 1)])
                .collect(),
            over("points_total", Some("g")),
        ),
        (
            "string_bytes_total",
            (0..LIMITS.string_bytes_total / LIMITS.string_bytes_each)
                .map(|i| rect(&format!("l{i}"), Some(&each)))
                .chain([rect("m", Some("a"))])
                .collect(),
            over("string_bytes_total", Some("m")),
        ),
        (
            "elements",
            (0..=LIMITS.elements)
                .map(|i| rect(&format!("e{i}"), None))
                .collect(),
            over("elements", None),
        ),
    ]
}

#[test]
fn each_case_alone_is_refused_for_its_limit() {
    for (name, blocks, want) in cases() {
        assert_eq!(err(&blocks), want, "{name}");
    }
}

#[test]
fn an_over_limit_element_before_an_invalid_one_is_refused_for_its_limit() {
    for (name, mut blocks, want) in cases() {
        blocks.push(broken());
        assert_eq!(err(&blocks), want, "{name}");
    }
}

#[test]
fn an_invalid_element_before_an_over_limit_one_is_refused_as_invalid() {
    for (name, blocks, _) in cases() {
        let blocks = [vec![broken()], blocks].concat();
        assert_eq!(invalid_id(&err(&blocks)), Some("zz"), "{name}");
    }
}

#[test]
fn a_total_crossed_by_a_duplicate_names_the_id_as_written() {
    let per = LIMITS.points_per_element;
    let mut blocks: Vec<String> = (0..LIMITS.points_total / per)
        .map(|i| pen(&format!("f{i}"), per))
        .collect();
    blocks.push(pen("f0", 1));
    assert_eq!(err(&blocks), over("points_total", Some("f0")));
}

#[test]
fn the_unknown_bytes_budget_is_whole_board_so_any_invalid_element_wins() {
    let half = "a".repeat(LIMITS.unknown_bytes_total / 2);
    let widgets = vec![
        format!("widget \"w\" blob=\"{half}\"\n"),
        format!("widget \"v\" blob=\"{half}\"\n"),
    ];
    assert_eq!(err(&widgets), over("unknown_bytes_total", None), "alone");
    for blocks in [
        [widgets.clone(), vec![broken()]].concat(),
        [vec![broken()], widgets.clone()].concat(),
    ] {
        assert_eq!(invalid_id(&err(&blocks)), Some("zz"));
    }
}
