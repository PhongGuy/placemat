//! A readable golden of where every canonical and hidden-character board puts its text: built
//! with the fixed-advance measure, so it is plain IEEE arithmetic and holds on every platform.

use std::fmt::Write as _;
use std::path::Path;

use placemat_core::board::{Kind, load};
use placemat_core::scene::{Label, Scene};

use crate::board_util::{CANONICAL, fixture};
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
    writeln!(
        out,
        "  world_size {:?} family {:?} at {:?}",
        l.world_size, l.family, l.at
    )
    .unwrap();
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
    let boards = CANONICAL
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
            "{} holds a CR: tests/fixtures/scene/.gitattributes must keep its `* -text`",
            path.display()
        );
    }
    bless_or_compare(
        &path,
        &render(),
        "text or label layout changed: line splitting, tags, measurement or placement moved",
    );
}

/// The walk the app used to run per label every frame: display chars that paint.
fn walked(l: &Label) -> usize {
    l.lines
        .iter()
        .map(|line| {
            line.text
                .chars()
                .filter(|c| !placemat_core::text::is_blank(*c))
                .count()
        })
        .sum()
}

#[test]
fn a_labels_stored_glyph_count_matches_a_walk_of_its_lines() {
    use placemat_core::board::{Arrow, ArrowEnd, Board, Boxed, Element, Point, Seed, Size, Text};

    use crate::util::{id, z};

    // Whitespace, a tab, hidden code points that become tags, combining marks, CJK and emoji.
    let texts = [
        "a b\n \tc\u{0301}e\u{0301} ",
        "x\u{202E}y\u{200B}\tz",
        "\u{6F22}\u{5B57} \u{304B}\u{306A}",
        "\u{1F600}\u{1F44D}\u{1F3FD} \u{1F468}\u{200D}\u{1F469}",
        "a\u{1680}b\u{3000}",
    ];
    let mut board = Board::new();
    let mut labelled = 0;
    for (i, t) in texts.iter().enumerate() {
        let n = i32::try_from(i).unwrap() * 500;
        let seed = Seed::new(1).unwrap();
        let text = Text::new(Point::new(n, 0), (*t).to_owned());
        let mut body = Boxed::new(Point::new(n, 200), Size::new(200, 100));
        body.label = Some((*t).to_owned());
        let mut arrow = Arrow::new(
            ArrowEnd::Free(Point::new(n, 400)),
            ArrowEnd::Free(Point::new(n + 100, 400)),
        );
        arrow.label = Some((*t).to_owned());
        for (k, kind) in [Kind::Text(text), Kind::Rect(body), Kind::Arrow(arrow)]
            .into_iter()
            .enumerate()
        {
            let e = Element::new(id(&format!("e{i}-{k}")), seed, z("a1"), kind);
            board.insert(e).unwrap();
            labelled += 1;
        }
    }
    let scene = Scene::build(&board, &STUB);
    let mut seen = 0;
    for v in scene.visible(everything()) {
        let l = v.geometry.label.as_ref().unwrap();
        assert_eq!(l.glyphs(), walked(l), "{}: {:?}", v.id, l.lines);
        seen += 1;
    }
    assert_eq!(seen, labelled, "every element carries its label");
}

#[test]
fn a_label_keeps_the_width_of_its_block() {
    use placemat_core::board::{Board, Boxed, Element, Point, Seed, Size, Text};

    use crate::util::{id, z};

    // The first line is the wide one: 9 chars at half an em of 20.
    let content = "nine char\nfour";
    let mut body = Boxed::new(Point::new(0, 0), Size::new(300, 100));
    body.label = Some(content.to_owned());
    let mut board = Board::new();
    for (name, kind) in [
        ("box", Kind::Rect(body)),
        (
            "text",
            Kind::Text(Text::new(Point::new(0, 200), content.to_owned())),
        ),
    ] {
        let seed = Seed::new(1).unwrap();
        board
            .insert(Element::new(id(name), seed, z("a1"), kind))
            .unwrap();
    }
    let scene = Scene::build(&board, &STUB);
    let mut seen = 0;
    for v in scene.visible(everything()) {
        let l = v.geometry.label.as_ref().unwrap();
        assert_eq!(l.width(), 90.0, "{}", v.id);
        seen += 1;
        if v.id.as_str() == "box" {
            // The block's middle is the box's.
            assert_eq!(l.at.0 + f64::from(l.width()) / 2.0, 150.0);
        }
    }
    assert_eq!(seen, 2);
}
