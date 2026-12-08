//! Unknown enum words: the field's default in a board above VERSION, Invalid at or below it.

use placemat_core::board::{
    Access, Align, Board, Dash, Element, ElementId, Fill, FillStyle, FontFamily, Head, Kind,
    LoadError, VERSION, WriteError, load, write,
};

const NEXT: u32 = VERSION + 1;

/// Each known word in the template and an unknown word to put in its place.
const CASES: [(&str, &str); 6] = [
    ("dash=dotted", "dash=wavy"),
    ("style=solid", "style=dots"),
    ("start=bar", "start=star"),
    ("end=dot", "end=star"),
    ("family=code", "family=serif"),
    ("align=right", "align=justify"),
];

/// A rect, arrow and text at `version` using no default word, with `old` replaced by `new` once.
fn board(version: u32, old: &str, new: &str) -> String {
    let text = format!(
        r##"placemat-board version={version}

rect "r" {{
    at 0 0
    seed 1
    size 10 10
    fill "#a5d8ff" style=solid
    stroke "#1e1e1e" width=2 roughness=1 dash=dotted
    z "a1"
}}

arrow "k" {{
    from 0 0
    seed 2
    to 100 0
    head start=bar end=dot
    stroke "#1e1e1e" width=2 roughness=1 dash=solid
    z "a2"
}}

text "t" {{
    at 0 0
    seed 3
    content "hi"
    font family=code size=20 align=right
    stroke "#1e1e1e" width=2 roughness=1 dash=solid
    z "a3"
}}
"##
    );
    assert!(text.contains(old), "{old} is in the template");
    text.replacen(old, new, 1)
}

fn element<'b>(b: &'b Board, id: &str) -> &'b Element {
    b.get(&ElementId::new(id).unwrap()).unwrap()
}

/// The words the loaded board holds: dash, fill style, heads, family, align.
fn words(b: &Board) -> (Dash, FillStyle, (Head, Head), FontFamily, Align) {
    let Kind::Rect(r) = &element(b, "r").kind else {
        panic!("r is a rect")
    };
    let Fill::Colour { style, .. } = r.fill else {
        panic!("r is filled")
    };
    let Kind::Arrow(a) = &element(b, "k").kind else {
        panic!("k is an arrow")
    };
    let Kind::Text(t) = &element(b, "t").kind else {
        panic!("t is a text")
    };
    (
        element(b, "r").stroke.dash,
        style,
        (a.heads.start, a.heads.end),
        t.font.family,
        t.font.align,
    )
}

#[test]
fn the_template_holds_no_default_word() {
    let loaded = load(board(VERSION, "", "").as_bytes()).unwrap();
    assert_eq!(loaded.access, Access::ReadWrite);
    assert_eq!(
        words(&loaded.board),
        (
            Dash::Dotted,
            FillStyle::Solid,
            (Head::Bar, Head::Dot),
            FontFamily::Code,
            Align::Right
        )
    );
}

#[test]
fn an_unknown_word_in_a_newer_board_reads_as_its_default() {
    let at = |old, new| load(board(NEXT, old, new).as_bytes()).unwrap().board;
    assert_eq!(words(&at("dash=dotted", "dash=wavy")).0, Dash::Solid);
    assert_eq!(
        words(&at("style=solid", "style=dots")).1,
        FillStyle::Hachure
    );
    assert_eq!(
        words(&at("start=bar", "start=star")).2,
        (Head::None, Head::Dot)
    );
    assert_eq!(
        words(&at("end=dot", "end=star")).2,
        (Head::Bar, Head::Arrow)
    );
    assert_eq!(
        words(&at("family=code", "family=serif")).3,
        FontFamily::Hand
    );
    assert_eq!(words(&at("align=right", "align=justify")).4, Align::Left);
}

#[test]
fn a_newer_board_with_an_unknown_word_is_read_only_and_refuses_to_write() {
    for (old, new) in CASES {
        let loaded =
            load(board(NEXT, old, new).as_bytes()).unwrap_or_else(|e| panic!("{new}: {e}"));
        assert_eq!(loaded.access, Access::ReadOnly { found: NEXT }, "{new}");
        assert_eq!(
            write(&loaded.board),
            Err(WriteError::ReadOnly { found: NEXT }),
            "{new}"
        );
    }
}

#[test]
fn an_unknown_word_at_this_version_is_invalid() {
    for (old, new) in CASES {
        let e = load(board(VERSION, old, new).as_bytes()).unwrap_err();
        assert!(
            matches!(&e, LoadError::Invalid { msg, .. } if msg.starts_with("unknown value")),
            "{new}: {e:?}"
        );
    }
}

#[test]
fn a_word_that_is_not_a_string_is_refused_at_every_version() {
    let e = load(board(VERSION, "dash=dotted", "dash=3").as_bytes()).unwrap_err();
    assert!(
        matches!(&e, LoadError::Invalid { msg, .. } if msg == "expected a string"),
        "{e:?}"
    );
    assert_eq!(
        load(board(NEXT, "dash=dotted", "dash=3").as_bytes()).unwrap_err(),
        LoadError::Newer { found: NEXT },
        "a newer board's refusal is reported as newer"
    );
}
