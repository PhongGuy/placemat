//! Helpers for the export tests.

use placemat_core::board::{Board, load};
use placemat_core::export::{self, Options};
use resvg::usvg;

pub fn svg_with(board: &Board, options: &Options) -> String {
    let mut out = Vec::new();
    export::svg(board, options, &mut out).unwrap();
    String::from_utf8(out).unwrap()
}

pub fn svg_of(board: &Board) -> String {
    svg_with(board, &Options::default())
}

/// The four viewBox numbers.
pub fn view_box(svg: &str) -> [f64; 4] {
    let v = svg
        .split("viewBox=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    let n: Vec<f64> = v.split(' ').map(|t| t.parse().unwrap()).collect();
    [n[0], n[1], n[2], n[3]]
}

/// A board under `tests/fixtures/`.
pub fn board(rel: &str) -> Board {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(rel);
    load(&std::fs::read(&path).unwrap()).unwrap().board
}

/// usvg reads it to a tree with content.
pub fn parses(svg: &str) {
    let tree = usvg::Tree::from_data(svg.as_bytes(), &usvg::Options::default()).unwrap();
    assert!(tree.root().has_children(), "an empty tree");
}

/// The elements the writer emits: the shapes, and the glyph defs and their uses.
const ELEMENTS: &[&str] = &["svg", "g", "path", "rect", "defs", "use"];

/// Nothing a board could inject: only allowlisted elements, no event handlers, every href a
/// glyph def, and no external or scripted content.
pub fn clean(svg: &str) {
    // The writer never escapes a character by number, so any reference could only hide a name.
    assert!(!svg.contains("&#"), "a character reference in the export");
    let lower = svg.to_ascii_lowercase();
    for bad in ["url(", "@import"] {
        assert!(!lower.contains(bad), "{bad} in the export");
    }
    // Every tag, opening or closing, must name an allowlisted element and end its name cleanly,
    // so a comment, a doctype or a prefixed name like `svg:script` fails too.
    for tag in svg.split('<').skip(1) {
        let tag = tag.strip_prefix('/').unwrap_or(tag);
        let name = tag
            .split(|c: char| !c.is_ascii_alphanumeric())
            .next()
            .unwrap();
        let after = tag[name.len()..].chars().next();
        assert!(
            ELEMENTS.contains(&name)
                && after.is_some_and(|c| c.is_whitespace() || c == '>' || c == '/'),
            "element <{}",
            tag.chars().take(20).collect::<String>()
        );
    }
    for (at, _) in lower.match_indices("on") {
        let before = lower[..at].chars().next_back();
        if !before.is_some_and(|c| c.is_whitespace() || c == '"' || c == '\'') {
            continue;
        }
        let rest = &lower[at + 2..];
        let name = rest.len()
            - rest
                .trim_start_matches(|c: char| c.is_ascii_alphabetic())
                .len();
        let handler = name > 0 && rest[name..].trim_start().starts_with('=');
        assert!(!handler, "an event handler {:?}", &rest[..name]);
    }
    for (at, _) in lower.match_indices("href") {
        let rest = svg[at + 4..].trim_start();
        let rest = rest.strip_prefix('=').map(str::trim_start).unwrap_or("");
        let quote = rest.chars().next().filter(|&q| q == '"' || q == '\'');
        let value = quote.map_or("", |q| rest[1..].split(q).next().unwrap());
        let digits = value
            .strip_prefix("#h")
            .or_else(|| value.strip_prefix("#i"))
            .unwrap_or("");
        assert!(
            !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()),
            "href {value:?}"
        );
    }
    assert!(!hex8(svg), "an eight-digit colour");
}

fn hex8(svg: &str) -> bool {
    svg.split('#')
        .skip(1)
        .any(|s| s.len() >= 8 && s.bytes().take(8).all(|b| b.is_ascii_hexdigit()))
}

/// Every number in an attribute value, `scale(...)` arguments left out.
pub fn numbers(svg: &str) -> Vec<String> {
    let mut out = Vec::new();
    for value in svg
        .split('"')
        .skip(1)
        .step_by(2)
        .filter(|v| !v.starts_with('#'))
    {
        let mut rest = value.to_owned();
        while let Some(at) = rest.find("scale(") {
            let end = rest[at..].find(')').map_or(rest.len(), |e| at + e + 1);
            rest.replace_range(at..end, " ");
        }
        out.extend(
            rest.split(|c: char| !(c.is_ascii_digit() || c == '-' || c == '.'))
                .filter(|t| t.bytes().any(|b| b.is_ascii_digit()))
                .map(str::to_owned),
        );
    }
    out
}
