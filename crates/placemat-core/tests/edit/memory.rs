//! Hand-run measurement of history memory and select-all regeneration time.

use std::collections::BTreeSet;
use std::time::Instant;

use placemat_core::board::{Colour, load};
use placemat_core::edit::{Document, Edit, HISTORY_BYTES, Selection, StylePatch};
use placemat_core::scene::Scene;

use crate::board_util::{fixture, limits_board};
use crate::util::STUB;

fn measure(name: &str, text: &str) {
    let loaded = load(text.as_bytes()).unwrap();
    let scene = Scene::build(&loaded.board, &STUB);
    let all: BTreeSet<_> = loaded.board.elements().map(|e| e.id.clone()).collect();
    let n = all.len();

    // Regeneration alone, on a copy, so its time is not charged to the edits.
    let mut copy = scene.clone();
    let t0 = Instant::now();
    copy.invalidate_many(&loaded.board, &STUB, &all);
    let regen = t0.elapsed();
    drop(copy);

    let mut d = Document::new(loaded, scene);
    d.select(all.iter().cloned().collect::<Selection>());
    let ids: Vec<_> = all.into_iter().collect();
    let t1 = Instant::now();
    // The limits board sits at the coordinate edge, so its translate may be refused whole.
    let moved = d
        .apply(
            Edit::Translate {
                ids: ids.clone(),
                dx: -7,
                dy: -3,
            },
            &STUB,
        )
        .is_ok();
    d.apply(Edit::Delete { ids }, &STUB).unwrap();
    let edits = t1.elapsed();
    println!(
        "{name}: elements {n}, invalidate_many {regen:?}, translated {moved}, \
         edits {edits:?}, history_bytes {} KiB, entries {}",
        d.history_bytes() / 1024,
        d.history_len(),
    );
}

#[test]
#[ignore = "measurement, run by hand: cargo test --release --test edit memory -- --ignored --nocapture"]
fn history_memory_and_regeneration() {
    measure("grid-10000", &fixture("perf/grid-10000.board"));
    measure(
        "limits",
        &placemat_core::board::write(&limits_board()).unwrap(),
    );
}

/// Restyles every element of `text` twelve times, alternating two stroke colours, and prints what
/// the first entry costs against the history byte cap and how many entries the cap keeps.
fn restyle(name: &str, text: &str) {
    let loaded = load(text.as_bytes()).unwrap();
    let scene = Scene::build(&loaded.board, &STUB);
    let ids: Vec<_> = loaded.board.elements().map(|e| e.id.clone()).collect();
    let n = ids.len();
    let mut d = Document::new(loaded, scene);
    let colours = [Colour::rgb(0xe0, 0x31, 0x31), Colour::rgb(0x19, 0x71, 0xc2)];
    let mut first = None;
    for round in 0..12 {
        let mut patch = StylePatch::default();
        patch.stroke_colour = Some(colours[round % 2]);
        let t = Instant::now();
        let changed = d
            .apply(
                Edit::Style {
                    ids: ids.clone(),
                    patch,
                },
                &STUB,
            )
            .unwrap();
        assert!(changed, "{name}: round {round} changed nothing");
        if round == 0 {
            first = Some((d.history_bytes(), t.elapsed()));
        }
    }
    let (entry, took) = first.unwrap();
    println!(
        "{name}: elements {n}, first restyle {took:?}, entry {} KiB, cap {} KiB, entries kept {} of 12, history_bytes {} KiB",
        entry / 1024,
        HISTORY_BYTES / 1024,
        d.history_len(),
        d.history_bytes() / 1024,
    );
    assert!(
        entry <= HISTORY_BYTES,
        "{name}: one restyle is larger than the history cap"
    );
}

#[test]
#[ignore = "measurement, run by hand: cargo test --release --test edit memory -- --ignored --nocapture"]
fn restyle_history_against_the_cap() {
    restyle("grid-10000", &fixture("perf/grid-10000.board"));
    restyle(
        "limits",
        &placemat_core::board::write(&limits_board()).unwrap(),
    );
}
