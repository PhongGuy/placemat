//! Fixture round trips, the generator's round trip, and a board filled to every limit.

use placemat_core::board::{
    Access, Board, Kind, LIMITS, Path, Point, Warning, WriteError, load, write,
};

use crate::boardgen;
use crate::util::{
    CANONICAL, STACKED_BOXES, all_kinds_board, cross_hatched_box, cross_hatched_box_with_a_mark,
    cross_hatched_boxes, el, extremes_board, fixture, hachured_box, id, limit, limits_board, rect,
    stacked_hachure_board, stacked_hachure_boxes, timed_frames,
};

/// The warnings a canonical fixture loads with: only `unknown` holds newer data.
pub(crate) fn newer_data(name: &str) -> Vec<Warning> {
    match name {
        "unknown" => vec![Warning::NewerData { elements: 5 }],
        _ => Vec::new(),
    }
}

#[test]
fn canonical_fixtures_round_trip_byte_identically() {
    let dir =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/boards/canonical");
    let mut present: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| {
            e.unwrap()
                .file_name()
                .to_string_lossy()
                .trim_end_matches(".board")
                .to_owned()
        })
        .collect();
    present.sort();
    assert_eq!(present, CANONICAL);
    for name in CANONICAL {
        let text = fixture(&format!("canonical/{name}.board"));
        assert!(!text.contains('\r'), "{name} has CR line endings");
        let loaded = load(text.as_bytes()).unwrap();
        assert_eq!(loaded.access, Access::ReadWrite, "{name}");
        assert_eq!(loaded.warnings, newer_data(name), "{name}");
        assert_eq!(write(&loaded.board).unwrap(), text, "{name}");
    }
}

#[test]
fn the_kind_fixtures_are_the_all_kinds_board() {
    let mut joined = Board::new();
    for name in [
        "arrow", "diamond", "ellipse", "freedraw", "line", "rect", "text",
    ] {
        for e in load(fixture(&format!("canonical/{name}.board")).as_bytes())
            .unwrap()
            .board
            .elements()
        {
            joined.insert(e.clone()).unwrap();
        }
    }
    assert_eq!(joined, all_kinds_board());
}

#[test]
fn a_newer_fixture_opens_read_only_and_refuses_to_save() {
    // The fixture is pinned at 2, one past the frozen format, so it stays newer after the bump.
    let loaded = load(fixture("readonly/newer.board").as_bytes()).unwrap();
    assert_eq!(loaded.access, Access::ReadOnly { found: 2 });
    assert_eq!((loaded.board.version(), loaded.board.len()), (2, 1));
    assert!(
        loaded.board.contains_id("h"),
        "the unknown hologram lost its key"
    );
    assert_eq!(write(&loaded.board), Err(WriteError::ReadOnly { found: 2 }));
}

#[test]
fn generated_boards_round_trip_and_write_idempotently() {
    for s in 0..300 {
        let b = boardgen::board(&mut fastrand::Rng::with_seed(s));
        let text = write(&b).unwrap();
        let loaded = load(text.as_bytes()).unwrap();
        assert!(
            loaded.warnings.is_empty(),
            "seed {s}: {:?}",
            loaded.warnings
        );
        assert_eq!(loaded.board, b, "seed {s}");
        assert_eq!(write(&loaded.board).unwrap(), text, "seed {s}");
    }
}

#[test]
fn a_board_at_every_limit_stays_under_the_hard_cap_and_reopens() {
    let mut b = limits_board();
    assert_eq!(limit(b.insert(rect("over", 0, 0))), Err("elements"));
    over_every_budget_by_one(&b);
    let text = write(&b).unwrap();
    println!(
        "limits board: {} bytes, {} under the hard cap",
        text.len(),
        LIMITS.hard_bytes.saturating_sub(text.len())
    );
    assert!(text.len() <= LIMITS.hard_bytes, "{} bytes", text.len());
    let again = load(text.as_bytes()).unwrap();
    // The unknown `widget` node that fills the unknown-bytes budget is newer data.
    assert_eq!(
        again.warnings,
        [
            Warning::NewerData { elements: 1 },
            Warning::OverTeamLimit { bytes: text.len() }
        ]
    );
    assert_eq!(again.board, b);
}

#[test]
fn the_stacked_hachure_board_is_within_the_limits_and_reopens() {
    let b = stacked_hachure_board();
    assert_eq!(b.len(), STACKED_BOXES, "every box went in");
    let again = load(write(&b).unwrap().as_bytes()).unwrap();
    assert_eq!(again.warnings, [], "a valid board loads clean");
    assert_eq!(again.board, b, "it round-trips");
    let small = stacked_hachure_boxes(1000);
    assert_eq!(small.len(), STACKED_BOXES, "every small box went in");
}

#[test]
fn the_hachured_box_is_one_dashed_hachured_rect_and_reopens() {
    use placemat_core::board::{Dash, Fill, FillStyle, Kind};
    let b = hachured_box(1000);
    let shapes: Vec<_> = b.elements().collect();
    assert_eq!(shapes.len(), 1);
    assert_eq!(shapes[0].stroke.dash, Dash::Dashed);
    let Kind::Rect(body) = &shapes[0].kind else {
        panic!("not a rect: {:?}", shapes[0].kind);
    };
    assert!(matches!(
        body.fill,
        Fill::Colour {
            style: FillStyle::Hachure,
            ..
        }
    ));
    let again = load(write(&b).unwrap().as_bytes()).unwrap();
    assert_eq!(again.board, b, "it round-trips");
}

#[test]
fn the_extremes_board_is_within_the_limits_and_reopens() {
    let b = extremes_board();
    let again = load(write(&b).unwrap().as_bytes()).unwrap();
    assert_eq!(again.board, b, "it round-trips");
}

/// Swaps the limits board's first arrow for an element one past each remaining budget, and
/// shows the same swap one smaller fits; refused edits leave `full` unchanged.
fn over_every_budget_by_one(full: &Board) {
    let pens = LIMITS.points_total / LIMITS.points_per_element;
    let arrows = LIMITS.elements - pens;
    let arrow = format!("{pens:0>32}");
    let line = |n: usize| {
        let path = Path::new(Point::new(0, 0), vec![Point::new(0, 0); n]);
        el(&arrow, 1, "a1", Kind::Line(path))
    };
    let mut b = full.clone();
    assert_eq!(
        limit(b.insert(line(1))),
        Err("points_total"),
        "one point over"
    );
    assert_eq!(limit(b.insert(line(0))), Ok(()), "no point fits");

    // The labels leave a remainder of the string budget unused; the first arrow may take it.
    let per_label = LIMITS.string_bytes_total / arrows;
    let room = per_label + LIMITS.string_bytes_total - per_label * arrows;
    let mut b = full.clone();
    let label = |n: usize| Some("a".repeat(n));
    assert_eq!(
        limit(b.set_label(&id(&arrow), label(room + 1))),
        Err("string_bytes_total"),
        "one byte over"
    );
    assert_eq!(
        limit(b.set_label(&id(&arrow), label(room))),
        Ok(()),
        "the remainder fits"
    );

    // The widget leaves 44 bytes: its blob is budget - 64 and its node writes 20 more. An
    // opener entry ` k=".."` writes its blob plus 5, so a 39-byte blob fills the budget.
    let with_blob = |n: usize| {
        let text = format!(
            "placemat-board version=1\n\nrect \"{arrow}\" k=\"{}\" {{\n    at 0 0\n    seed 1\n    size 1 1\n    fill none\n    stroke \"#000000\" width=1 roughness=0 dash=solid\n    z \"a1\"\n}}\n",
            "a".repeat(n)
        );
        load(text.as_bytes())
            .unwrap()
            .board
            .elements()
            .next()
            .unwrap()
            .clone()
    };
    let mut b = full.clone();
    assert_eq!(
        limit(b.insert(with_blob(40))),
        Err("unknown_bytes_total"),
        "one byte over"
    );
    assert_eq!(limit(b.insert(with_blob(39))), Ok(()), "exactly full");
}

#[test]
fn the_cross_hatched_stack_is_solid_stroke_one_boxes_and_reopens() {
    use placemat_core::board::{Dash, Fill, FillStyle, Kind};
    let b = cross_hatched_boxes(3, 4000);
    assert_eq!(b.len(), 3, "every box went in");
    for e in b.elements() {
        assert_eq!((e.stroke.width, e.stroke.dash), (10, Dash::Solid));
        let Kind::Rect(body) = &e.kind else {
            panic!("not a rect: {:?}", e.kind);
        };
        assert!(matches!(
            body.fill,
            Fill::Colour {
                style: FillStyle::CrossHatch,
                ..
            }
        ));
    }
    let again = load(write(&b).unwrap().as_bytes()).unwrap();
    assert_eq!(again.board, b, "it round-trips");
}

#[test]
fn a_lone_box_is_its_seeds_box_of_the_stack() {
    let stack = cross_hatched_boxes(13, 4000);
    for (seed, want) in (1..=13).zip(stack.elements()) {
        let b = cross_hatched_box(seed);
        assert_eq!(b.elements().collect::<Vec<_>>(), [want], "seed {seed}");
        assert_eq!(want.seed.get(), seed);
    }
}

#[test]
fn the_marked_box_is_the_hatched_box_over_a_mark_that_makes_the_board_taller() {
    use placemat_core::board::Kind;
    let b = cross_hatched_box_with_a_mark();
    let sides = b.elements().map(|e| {
        let Kind::Rect(body) = &e.kind else {
            panic!("not a rect: {:?}", e.kind);
        };
        (body.at.y, body.size.h)
    });
    let boxes: Vec<_> = sides.collect();
    assert_eq!(
        boxes,
        [(-2415, 10), (-2000, 4000)],
        "the mark lies under the box"
    );
}

#[test]
fn every_timed_frame_has_its_own_name_and_a_board_that_reopens() {
    let mut names = std::collections::BTreeSet::new();
    for f in timed_frames() {
        assert!(names.insert(f.name), "{} twice", f.name);
        let again = load(write(&f.board).unwrap().as_bytes()).unwrap();
        assert_eq!(again.board, f.board, "{}", f.name);
        assert!(f.canvas >= 766 && f.width >= 1280, "{}", f.name);
        // A frame gets to its view by notches and one drag, or names the view itself.
        assert_eq!(f.notches > 0, f.view.is_none(), "{}", f.name);
        let ways = [f.far, f.rim, f.view.is_some()];
        assert!(
            ways.iter().filter(|w| **w).count() < 2,
            "{} goes one way",
            f.name
        );
        assert!(
            !f.far || f.board.len() > 1,
            "{} is reached by its mark",
            f.name
        );
    }
}
