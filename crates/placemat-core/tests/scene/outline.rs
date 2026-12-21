//! `Scene::outline`: the full scene without fill lines, with the same bounds, kept at its
//! depth through every edit.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use placemat_core::board::{Board, Dash, FillStyle, load};
use placemat_core::scene::{Scene, SetKind, TextMeasure};

use crate::util::{STUB, arrow, everything, id, rect, rows, shaped, z};
use crate::worst;

/// Every `.board` under `tests/fixtures` that loads, with its path.
fn fixtures() -> Vec<(PathBuf, Board)> {
    let mut out = Vec::new();
    let mut stack = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|x| x == "board")
                && let Ok(loaded) = load(&std::fs::read(&path).unwrap())
            {
                out.push((path, loaded.board));
            }
        }
    }
    out
}

/// The outline and full scenes of `board` agree on bounds, order, origins, flags and arrows,
/// and the outline holds no fill lines.
fn agree(name: &str, board: &Board) {
    let (outline, full) = (Scene::outline(board, &STUB), Scene::build(board, &STUB));
    for e in board.paint_order() {
        let draft = Scene::draft(e, board, &STUB).bounds;
        assert_eq!(outline.bounds_of(&e.id), Some(draft), "{name} {}", e.id);
        assert_eq!(full.bounds_of(&e.id), Some(draft), "{name} {}", e.id);
        let (a, b): (Vec<_>, Vec<_>) = (
            outline.bound_to(&e.id).collect(),
            full.bound_to(&e.id).collect(),
        );
        assert_eq!(a, b, "{name} {}", e.id);
    }
    assert_eq!(outline.bounds(), full.bounds(), "{name}");
    let order = |s: &Scene| {
        s.visible(everything())
            .map(|v| (v.id.clone(), v.rank, v.origin))
            .collect::<Vec<_>>()
    };
    assert_eq!(order(&outline), order(&full), "{name}");
    let (a, b): (Vec<_>, Vec<_>) = (outline.findings().collect(), full.findings().collect());
    assert_eq!(a, b, "{name}");
    let sketched = outline
        .visible(everything())
        .any(|v| v.geometry.rough.iter().any(|s| s.kind == SetKind::Sketch));
    assert!(!sketched, "{name}: the outline build drew fill lines");
}

#[test]
fn the_outline_and_full_builds_agree_on_every_fixture_and_worst_board() {
    let boards = fixtures();
    assert!(
        boards.len() > 30,
        "only {} fixture boards loaded",
        boards.len()
    );
    for (path, board) in &boards {
        agree(&path.display().to_string(), board);
    }
    for (name, board) in [
        ("hatched", worst::hatched(3)),
        ("ink", worst::ink()),
        ("text_plain", worst::text_plain()),
        ("text_tags", worst::text_tags()),
    ] {
        agree(name, &board);
    }
}

/// A cross-hatched box `h` at `at`, a plain rect `r`, and an arrow `x` from `h` to `r`.
fn linked(at: (i32, i32)) -> Board {
    let mut h = shaped(
        0,
        at,
        (300, 200),
        Some(FillStyle::CrossHatch),
        (20, 30, Dash::Solid),
        11,
    );
    (h.id, h.z) = (id("h"), z("a1"));
    let mut b = Board::new();
    for e in [h, rect("r", "a2", 600, 0), arrow("x", "a3", "h", "r")] {
        b.insert(e).unwrap();
    }
    b
}

type Build = fn(&Board, &dyn TextMeasure) -> Scene;

#[test]
fn an_outline_scene_stays_outline_through_every_edit() {
    let (before, after) = (linked((0, 0)), linked((40, 500)));
    let moved = BTreeSet::from([id("h"), id("r")]);
    for (name, build) in [
        ("outline", Scene::outline as Build),
        ("full", Scene::build as Build),
    ] {
        let fresh = rows(&build(&after, &STUB), everything());
        let mut one = build(&before, &STUB);
        one.invalidate(&after, &STUB, &id("h"));
        assert_eq!(rows(&one, everything()), fresh, "{name}: invalidate");
        let mut many = build(&before, &STUB);
        many.invalidate_many(&after, &STUB, &moved);
        assert_eq!(rows(&many, everything()), fresh, "{name}: invalidate_many");
    }
}

#[test]
fn dependents_draft_the_same_arrows_from_outline_and_full_scenes() {
    let before = linked((0, 0));
    let h = linked((40, 500)).get(&id("h")).unwrap().clone();
    let outline =
        Scene::outline(&before, &STUB).dependents(&before, std::slice::from_ref(&h), &STUB);
    let full = Scene::build(&before, &STUB).dependents(&before, std::slice::from_ref(&h), &STUB);
    assert_eq!(outline.len(), 1, "{outline:?}");
    assert_eq!(outline, full);
}
