//! A readable golden of where every canonical and hidden-character board puts its text: built
//! with the fixed-advance measure, so it is plain IEEE arithmetic and holds on every platform.

use std::fmt::Write as _;
use std::path::Path;

use placemat_core::board::{Kind, load};
use placemat_core::scene::{Label, Scene};

use crate::board_util::fixture;
use crate::golden::BOARDS;
use crate::util::{STUB, bless_or_compare, everything};

/// Printable ASCII as-is with `\` and `"` escaped, anything else as `\u{XXXX}`, so the file
/// stays plain ASCII and no hidden character can hide in it.
fn escaped(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' | '"' => {
                out.push('\\');
                out.push(c);
            }
            ' '..='~' => out.push(c),
            _ => write!(out, "\\u{{{:04X}}}", u32::from(c)).unwrap(),
        }
    }
    out
}

fn label(out: &mut String, l: &Label) {
    writeln!(out, "  world_size {:?} at {:?}", l.world_size, l.at).unwrap();
    for line in &l.lines {
        writeln!(
            out,
            "  line \"{}\" hidden {:?}",
            escaped(&line.text),
            line.hidden
        )
        .unwrap();
    }
}

// Arrows' bounds go through libm and free text's are its measured block, so only text's are kept.
fn render() -> String {
    let boards = BOARDS
        .iter()
        .map(|n| format!("canonical/{n}.board"))
        .chain(["hidden/labels.board".to_owned()]);
    let mut out = String::new();
    for rel in boards {
        let board = load(fixture(&rel).as_bytes()).unwrap().board;
        for v in Scene::build(&board, &STUB).visible(everything()) {
            writeln!(out, "{rel} {} origin {:?}", v.id, v.origin).unwrap();
            if matches!(board.get(v.id).unwrap().kind, Kind::Text(_)) {
                let b = v.bounds;
                writeln!(out, "  bounds {:?} {:?} {:?} {:?}", b.x0, b.y0, b.x1, b.y1).unwrap();
            }
            match &v.geometry.label {
                Some(l) => label(&mut out, l),
                None => writeln!(out, "  no label").unwrap(),
            }
        }
    }
    out
}

#[test]
fn text_and_label_layout_match_the_golden() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/scene/layout.txt");
    // A CRLF checkout would otherwise surface only as an unexplained drift.
    if let Ok(on_disk) = std::fs::read_to_string(&path) {
        assert!(
            !on_disk.contains('\r'),
            "{} holds a CR: .gitattributes must keep \
             `crates/placemat-core/tests/fixtures/scene/*.txt text eol=lf` and \
             tests/fixtures/scene/.gitattributes its `* -text`",
            path.display()
        );
    }
    bless_or_compare(
        &path,
        &render(),
        "text or label layout changed: line breaking, caps, tags or placement moved",
    );
}
