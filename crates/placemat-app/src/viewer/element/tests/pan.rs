//! What a late look leaves in the price cache, which one zoom's frames share: the records of the
//! fill it priced, which no frame would have walked without it.

use super::hatch_cut::{CANVAS, centred, plan_with};
use super::replay::with;
use super::slot::{CROSS, boxed};
use super::*;

/// The scale and the zoom of every view here.
const AT: (f64, f64) = (2.0, 3.0);

/// `centre` mid canvas.
fn over(centre: (f64, f64)) -> View {
    centred(CANVAS, AT.0, AT.1, centre)
}

/// Each item's rank, detail, route and label, in paint order.
fn looks(planned: &[Planned<'_>]) -> Vec<(u32, Grant, bool)> {
    let look = |p: &Planned<'_>| (p.v.rank, p.grant, p.route == Route::Cut);
    planned.iter().map(look).collect()
}

/// While the cache has room, the frames of a pan paint what each would from caches of its own.
#[test]
fn a_long_pan_with_late_looks_paints_what_fresh_caches_would() {
    // Three hatched boxes in a row, a mark on each corner the pan passes, outlines beneath.
    let row = (0..3).flat_map(|i| {
        let x = 4200 * i;
        [
            boxed(&format!("c{i}"), (x, 0), (4000, 4000), CROSS, 10),
            boxed(&format!("t{i}"), (x - 4, -4), (8, 8), None, 10),
            boxed(&format!("a{i}"), (x - 60, -30), (90, 50), CROSS, 10),
        ]
    });
    let board = with(Board::new(), row);
    let scene = Scene::build(&board, &MEASURE);
    let mut warm = PriceCache::default();
    let mut late = BTreeSet::new();
    for step in 0..=60 {
        let view = over((f64::from(step) * 150.0 - 90.0, 0.0));
        let (planned, kept, _) = plan_with(warm, &scene, &board, view);
        let (fresh, ..) = plan_with(PriceCache::default(), &scene, &board, view);
        assert_eq!(looks(&planned), looks(&fresh), "step {step}");
        late.extend(
            planned
                .iter()
                .filter(|p| p.late.is_some())
                .map(|p| p.v.rank),
        );
        warm = kept;
    }
    assert_eq!(late.len(), 3, "each box was raised at its corner");
    // One walk a fill, however many frames look at it.
    let held = warm.records();
    assert!(held < 4 * BOX_SUBPATHS as usize, "{held} records");
}

/// The bound on that: a late look can use up the last room of the cache, and then an item met later
/// under the same zoom is priced whole, as every item is in a cache that is full.
#[test]
fn a_late_look_can_fill_the_cache_for_an_item_met_later() {
    let items = [
        boxed("c", (0, 0), (4000, 4000), CROSS, 10),
        // Skipped like the box on top of it, and not looked at.
        boxed("b", (0, 0), (4000, 4000), CROSS, 10),
        boxed("t", (-4, -4), (8, 8), None, 10),
        boxed("d", (20_000, 0), (4000, 4000), None, 10),
        boxed("u", (19_996, 1996), (8, 8), CROSS, 10),
    ];
    let board = with(Board::new(), items);
    let scene = Scene::build(&board, &MEASURE);
    let (near, far) = (over((0.0, 0.0)), over((20_000.0, 2000.0)));
    let plan = |prices, view| {
        let (planned, prices, _) = plan_with(prices, &scene, &board, view);
        (planned, prices)
    };
    let outlined = |prices| {
        let (planned, prices) = plan(prices, far);
        let d = planned.iter().find(|p| p.item.id.as_str() == "d").unwrap();
        (d.grant.detail, looks(&planned), prices.records())
    };
    let (first, warm) = plan(PriceCache::default(), near);
    assert!(
        first.iter().any(|p| p.late.is_some()),
        "the box is looked at"
    );
    let (held, fill) = (warm.records(), BOX_SUBPATHS as usize);
    assert!(held < 2 * fill, "{held} records: more than one fill's");
    // With room nothing changes.
    let (detail, with_room, _) = outlined(warm);
    assert_eq!(detail, Detail::Full);
    assert_eq!(outlined(PriceCache::default()).1, with_room);
    // A cache that ends exactly with that fill: without the late look it would have had the fill's
    // records to spare, and the far box would have kept its rough outline.
    assert_eq!(outlined(PriceCache::with_cap(fill)).1, with_room);
    let (_, full) = plan(PriceCache::with_cap(held), near);
    assert_eq!(full.records(), held);
    let (detail, without, records) = outlined(full);
    assert_eq!((detail, records), (Detail::Simple, held));
    assert_eq!(outlined(PriceCache::with_cap(0)).1, without);
}
