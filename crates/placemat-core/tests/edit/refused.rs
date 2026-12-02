//! Restyles at the edges: no-ops, missing ids, read-only boards, values at and past the range,
//! and stored data (unknown entries, an alpha) that must survive.

use placemat_core::board::{Colour, Dash, Limit};
use placemat_core::edit::{EditError, StylePatch};

use crate::board_util::fixture;
use crate::style::{WEB, WEB_STROKE, canonical, golden, patch, style, styled, unchanged};
use crate::util::{STUB, doc_from_text, in_block, text};

#[test]
fn a_pick_that_changes_nothing_records_nothing() {
    let rect = canonical("rect");
    let same = patch(|p| {
        p.stroke_colour = Some(Colour::rgb(0x1e, 0x1e, 0x1e));
        p.width = Some(20);
        p.dash = Some(Dash::Solid);
    });
    unchanged(&rect, &[WEB], same);
    unchanged(&rect, &[WEB], StylePatch::default());
    unchanged(&rect, &[], patch(|p| p.width = Some(40)));
}

#[test]
fn ids_not_on_the_board_are_skipped() {
    let rect = canonical("rect");
    unchanged(&rect, &["zz404zzz"], patch(|p| p.width = Some(40)));
    let got = styled(&rect, &["zz404zzz", WEB], patch(|p| p.width = Some(40)));
    let wide = r##"stroke "#1e1e1e" width=4 roughness=1 dash=solid"##;
    assert_eq!(got, in_block(&rect, WEB, WEB_STROKE, wide));
}

#[test]
fn unknown_entries_on_the_stroke_line_survive() {
    golden(
        &canonical("unknown"),
        "c",
        patch(|p| p.width = Some(40)),
        r##"stroke "#000000" width=1 roughness=0 dash=solid glow=#true"##,
        r##"stroke "#000000" width=4 roughness=0 dash=solid glow=#true"##,
    );
}

#[test]
fn a_read_only_board_refuses_a_restyle() {
    let mut d = doc_from_text(&fixture("readonly/newer.board"));
    assert!(d.is_read_only());
    let before = d.board().clone();
    let wide = patch(|p| p.width = Some(40));
    assert!(matches!(
        d.apply(style(&["a"], wide), &STUB),
        Err(EditError::ReadOnly)
    ));
    assert_eq!(d.history_len(), 0);
    assert_eq!(d.board(), &before);
}

#[test]
fn an_out_of_range_width_or_roughness_is_refused_whole() {
    let rect = canonical("rect");
    let wide = patch(|p| p.width = Some(1001));
    let rough = patch(|p| p.roughness = Some(101));
    for p in [wide, rough] {
        let mut d = doc_from_text(&rect);
        match d.apply(style(&[WEB, "7hWc4nRd"], p), &STUB) {
            Err(EditError::Limit(r)) => assert_eq!(r.limit, Limit::Range, "{p:?}"),
            other => panic!("{p:?}: {other:?}"),
        }
        assert_eq!(d.history_len(), 0);
        assert!(!d.is_dirty());
        assert_eq!(text(&d), rect);
    }
}

#[test]
fn the_largest_width_and_roughness_are_accepted() {
    let rect = canonical("rect");
    let widest = r##"stroke "#1e1e1e" width=100 roughness=1 dash=solid"##;
    golden(
        &rect,
        WEB,
        patch(|p| p.width = Some(1000)),
        WEB_STROKE,
        widest,
    );
    let roughest = r##"stroke "#1e1e1e" width=2 roughness=10 dash=solid"##;
    golden(
        &rect,
        WEB,
        patch(|p| p.roughness = Some(100)),
        WEB_STROKE,
        roughest,
    );
}

#[test]
fn an_untouched_stroke_colour_keeps_its_alpha() {
    let rect = canonical("rect").replacen(
        WEB_STROKE,
        r##"stroke "#1e1e1eff" width=2 roughness=1 dash=solid"##,
        1,
    );
    golden(
        &rect,
        WEB,
        patch(|p| p.width = Some(40)),
        r##"stroke "#1e1e1eff" width=2 roughness=1 dash=solid"##,
        r##"stroke "#1e1e1eff" width=4 roughness=1 dash=solid"##,
    );
}
