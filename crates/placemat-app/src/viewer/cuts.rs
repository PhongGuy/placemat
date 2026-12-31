//! The fills one frame cut to its canvas, so that its plan prices and its paint strokes the same
//! cuts, and an identical frame after it does neither again. A cut holds for one view only, so
//! the store keeps no more than the last frame's.

use std::collections::HashMap;

use gpui_kit::Path;
use placemat_core::scene::Rect;

use crate::viewer::budget::{PathCost, SHADE_SLOT_LINE_MAX};
use crate::viewer::cut::Cut;
use crate::viewer::prices::Key;

/// One fill set's cut, its price and the path last stroked from it.
#[derive(Debug)]
struct Set {
    cut: Cut,
    cost: PathCost,
    /// The canvas corner it was stroked for, bit for bit, and the path, None when it paints none.
    path: Option<([u32; 2], Option<Path>)>,
}

/// One item's cut fill sets.
#[derive(Debug, Default)]
struct Held {
    /// The item's origin in device px that the sets were cut for; None before they are.
    anchor: Option<(f64, f64)>,
    sets: Vec<Set>,
    /// Whether the running frame asked for them.
    asked: bool,
}

/// The cut fills of the last frame by paint rank, held while the key, the canvas and the item's
/// anchor stay the same to the bit.
#[derive(Debug, Default)]
pub(crate) struct CutStore {
    /// What every cut was made under: the key and the canvas in device px.
    under: Option<(Key, [u64; 4])>,
    held: HashMap<u32, Held>,
    #[cfg(test)]
    made: usize,
    #[cfg(test)]
    strokes: usize,
}

impl CutStore {
    /// Starts a frame under `key` on the canvas `clip`, device px. A change of either drops every
    /// cut.
    pub(crate) fn begin(&mut self, key: Key, clip: Rect) {
        let under = (key, [clip.x0, clip.y0, clip.x1, clip.y1].map(f64::to_bits));
        if self.under != Some(under) {
            self.held.clear();
            self.under = Some(under);
        }
        for held in self.held.values_mut() {
            held.asked = false;
        }
    }

    /// The price of each cut set of the item at `rank`, in paint order. `make` cuts and prices
    /// them, unless they are held for the same `anchor`: the item's origin in device px.
    pub(crate) fn prices(
        &mut self,
        rank: u32,
        anchor: (f64, f64),
        make: impl FnOnce() -> Vec<(Cut, PathCost)>,
    ) -> impl Iterator<Item = PathCost> + '_ {
        let bits = |(x, y): (f64, f64)| (x.to_bits(), y.to_bits());
        let held = self.held.entry(rank).or_default();
        if held.anchor.map(bits) != Some(bits(anchor)) {
            let set = |(cut, cost)| Set {
                cut,
                cost,
                path: None,
            };
            held.sets = make().into_iter().map(set).collect();
            held.anchor = Some(anchor);
            #[cfg(test)]
            {
                self.made += 1;
            }
        }
        held.asked = true;
        held.sets.iter().map(|set| set.cost)
    }

    /// What the cut sets of the item at `rank` charge the free slot together, under `clip` and for
    /// the anchor they were cut for. None when they are not held, or when their lines add up to
    /// more than [`SHADE_SLOT_LINE_MAX`].
    pub(crate) fn slot_shade(&self, rank: u32, clip: Rect) -> Option<u64> {
        (self.line(rank)? <= SHADE_SLOT_LINE_MAX)
            .then(|| self.sum(rank, |cut, anchor| cut.slot_shade(anchor, clip)))?
    }

    /// The line the cut sets of the item at `rank` draw together, for the anchor they were cut for;
    /// None when they are not held.
    pub(crate) fn line(&self, rank: u32) -> Option<u64> {
        self.sum(rank, Cut::slot_line)
    }

    /// What `of` gives for each cut set of the item at `rank` and its anchor, added up; None when
    /// they are not held.
    fn sum(&self, rank: u32, of: impl Fn(&Cut, (f64, f64)) -> u64) -> Option<u64> {
        let held = self.held.get(&rank)?;
        let anchor = held.anchor?;
        let each = held.sets.iter().map(|set| of(&set.cut, anchor));
        Some(each.fold(0, u64::saturating_add))
    }

    /// Ends a frame's plan: drops the cuts it did not ask for.
    pub(crate) fn trim(&mut self) {
        self.held.retain(|_, held| held.asked);
    }

    /// The path of the `index`th cut set of the item at `rank`, on a canvas whose top left is at
    /// `corner` in the window, logical px; stroked only when the last one was for another corner.
    /// None when the set is not held or paints nothing.
    pub(crate) fn path(&mut self, rank: u32, index: usize, corner: (f32, f32)) -> Option<Path> {
        let held = self.held.get_mut(&rank)?;
        let (anchor, set) = (held.anchor?, held.sets.get_mut(index)?);
        let at = [corner.0, corner.1].map(f32::to_bits);
        if let Some((_, path)) = set.path.as_ref().filter(|(on, _)| *on == at) {
            return path.clone();
        }
        #[cfg(test)]
        {
            self.strokes += 1;
        }
        let path = set.cut.place(anchor, corner);
        set.path = Some((at, path.clone()));
        path
    }
}

#[cfg(test)]
impl CutStore {
    /// How many times an item was cut.
    pub(crate) fn made(&self) -> usize {
        self.made
    }

    /// How many times a path was stroked.
    pub(crate) fn strokes(&self) -> usize {
        self.strokes
    }

    /// How many items are held.
    pub(crate) fn len(&self) -> usize {
        self.held.len()
    }
}

#[cfg(test)]
mod tests {
    use placemat_core::scene::{Op, OpSet, SetKind};

    use super::*;
    use crate::viewer::cut::Pen;

    fn canvas() -> Rect {
        Rect::new(0.0, 0.0, 200.0, 100.0)
    }

    fn key() -> Key {
        Key::new(1, 1.0, 1.0)
    }

    /// One line across the canvas, cut for an item at `anchor`, with its price.
    fn line(anchor: (f64, f64)) -> Vec<(Cut, PathCost)> {
        let ops = vec![Op::Move(-500.0, 50.0), Op::Line(500.0, 50.0)];
        let pen = Pen {
            width: 2.0,
            zoom: 1.0,
            scale: 1.0,
        };
        let cut = Cut::new(&OpSet::new(SetKind::Sketch, ops), pen, anchor, canvas());
        let cost = cut.cost(anchor, canvas());
        vec![(cut, cost)]
    }

    /// Prices the line at `rank` and `anchor` in one frame under `key` on `clip`.
    fn frame(cuts: &mut CutStore, key: Key, clip: Rect, anchor: (f64, f64)) -> Vec<PathCost> {
        cuts.begin(key, clip);
        let costs = cuts.prices(3, anchor, || line(anchor)).collect();
        cuts.trim();
        costs
    }

    #[test]
    fn an_identical_frame_reads_the_same_cut_and_strokes_it_once() {
        let mut cuts = CutStore::default();
        let first = frame(&mut cuts, key(), canvas(), (0.0, 0.0));
        assert_eq!(first, [line((0.0, 0.0))[0].1]);
        assert!(cuts.path(3, 0, (0.0, 0.0)).is_some());
        assert_eq!(frame(&mut cuts, key(), canvas(), (0.0, 0.0)), first);
        assert!(cuts.path(3, 0, (0.0, 0.0)).is_some());
        assert_eq!((cuts.made(), cuts.strokes()), (1, 1));
        // The canvas moving in its window moves the path, not the cut.
        assert!(cuts.path(3, 0, (0.0, 34.0)).is_some());
        assert_eq!((cuts.made(), cuts.strokes()), (1, 2));
    }

    #[test]
    fn a_key_a_canvas_or_an_anchor_one_bit_off_cuts_again() {
        let mut cuts = CutStore::default();
        frame(&mut cuts, key(), canvas(), (0.0, 0.0));
        let wider = Rect::new(0.0, 0.0, 200.0_f64.next_up(), 100.0);
        let changes = [
            (key(), canvas(), (0.0_f64.next_up(), 0.0)),
            (key(), canvas(), (0.0_f64.next_up(), -0.0)),
            (key(), wider, (0.0_f64.next_up(), -0.0)),
            (Key::new(2, 1.0, 1.0), wider, (0.0_f64.next_up(), -0.0)),
        ];
        for (n, (key, clip, anchor)) in (2..).zip(changes) {
            frame(&mut cuts, key, clip, anchor);
            assert_eq!((cuts.made(), cuts.len()), (n, 1), "change {n}");
        }
    }

    /// A square canvas that holds millions of px of hatching.
    fn wide() -> Rect {
        Rect::new(0.0, 0.0, 4000.0, 4000.0)
    }

    /// `count` level lines across the canvas and one more `last` px long, as one cut set.
    fn lines(count: usize, last: f64) -> (Cut, PathCost) {
        let across = (0..=count).flat_map(|i| {
            let (y, long) = (50.0 + i as f64 * 0.5, if i < count { 3900.0 } else { last });
            [Op::Move(50.0, y), Op::Line(50.0 + long, y)]
        });
        let pen = Pen {
            width: 2.0,
            zoom: 1.0,
            scale: 1.0,
        };
        let set = OpSet::new(SetKind::Sketch, across.collect());
        let cut = Cut::new(&set, pen, (0.0, 0.0), wide());
        let cost = cut.cost((0.0, 0.0), wide());
        (cut, cost)
    }

    /// What the store says of an item with the cut sets `sets`.
    fn slot_shade_of(sets: Vec<(Cut, PathCost)>) -> Option<u64> {
        let mut cuts = CutStore::default();
        cuts.begin(key(), wide());
        assert!(cuts.prices(3, (0.0, 0.0), || sets).count() > 0);
        cuts.slot_shade(3, wide())
    }

    #[test]
    fn the_slot_pays_for_line_up_to_its_limit_and_no_further() {
        let limit = crate::viewer::budget::SHADE_SLOT_LINE_MAX;
        let drawn = |count, last| lines(count, last).0.slot_line((0.0, 0.0));
        let (mut count, mut over) = (1, 7000);
        while over - count > 1 {
            let half = usize::midpoint(count, over);
            *(if drawn(half, 1.0) <= limit {
                &mut count
            } else {
                &mut over
            }) = half;
        }
        // The last line's length sets the sum to the unit.
        let length_of = |want: u64| {
            let (mut short, mut long) = (1.0, 3900.0);
            for _ in 0..50 {
                let half = f64::midpoint(short, long);
                *(if drawn(count, half) <= want {
                    &mut short
                } else {
                    &mut long
                }) = half;
            }
            assert_eq!(drawn(count, short), want);
            short
        };
        for (want, pays) in [(limit, true), (limit + 1, false)] {
            let set = lines(count, length_of(want));
            assert_eq!(slot_shade_of(vec![set]).is_some(), pays, "{want}");
        }
    }

    #[test]
    fn the_slot_weighs_the_line_of_all_an_items_cut_sets_together() {
        let limit = crate::viewer::budget::SHADE_SLOT_LINE_MAX;
        // More than half of what the slot pays for, but not all of it.
        let half = limit / 2 + 1..=limit;
        let set = || {
            let mut sets = (1..70).map(|n| lines(100 * n, 1.0));
            let set = sets.find(|(cut, _)| half.contains(&cut.slot_line((0.0, 0.0))));
            set.unwrap()
        };
        assert!(slot_shade_of(vec![set()]).is_some());
        assert_eq!(slot_shade_of(vec![set(), set()]), None);
    }

    /// The slot gives no price past its line limit, and the line itself is still there to read.
    #[test]
    fn an_items_line_is_that_of_all_its_cut_sets() {
        let (at, mut cuts) = ((0.0, 0.0), CutStore::default());
        cuts.begin(key(), wide());
        let (few, many) = (lines(100, 1.0), lines(6900, 1.0));
        let want = few.0.slot_line(at) + many.0.slot_line(at);
        assert!(want > SHADE_SLOT_LINE_MAX, "{want}");
        assert_eq!(cuts.prices(3, at, || vec![few, many]).count(), 2);
        assert_eq!(cuts.line(3), Some(want));
        assert_eq!(cuts.slot_shade(3, wide()), None);
        assert_eq!(cuts.line(4), None, "an item not cut");
    }

    #[test]
    fn an_items_slot_price_is_that_of_all_its_cut_sets() {
        let mut cuts = CutStore::default();
        let at = (3.0, -7.0);
        cuts.begin(key(), canvas());
        let two = || line(at).into_iter().chain(line(at)).collect();
        assert_eq!(cuts.prices(3, at, two).count(), 2);
        let one = line(at)[0].0.slot_shade(at, canvas());
        // The canvas counts once a set, as a set's own price has it.
        assert!(one > 200 * 100 && one < u64::MAX);
        assert_eq!(cuts.slot_shade(3, canvas()), Some(2 * one));
        assert_eq!(cuts.slot_shade(4, canvas()), None, "an item not cut");
        // A set with nothing on the canvas charges nothing.
        let off = Cut::new(
            &OpSet::new(
                SetKind::Sketch,
                vec![Op::Move(0.0, 900.0), Op::Line(9.0, 900.0)],
            ),
            Pen {
                width: 2.0,
                zoom: 1.0,
                scale: 1.0,
            },
            at,
            canvas(),
        );
        assert_eq!((off.slot_shade(at, canvas()), off.slot_line(at)), (0, 0));
        cuts.trim();
        frame(&mut cuts, key(), canvas(), (0.0, 0.0));
        assert_eq!(
            cuts.slot_shade(3, canvas()),
            Some(line((0.0, 0.0))[0].0.slot_shade((0.0, 0.0), canvas()))
        );
    }

    #[test]
    fn only_the_cuts_this_frame_asked_for_are_held() {
        let mut cuts = CutStore::default();
        cuts.begin(key(), canvas());
        for rank in [1, 2] {
            assert_eq!(
                cuts.prices(rank, (0.0, 0.0), || line((0.0, 0.0))).count(),
                1
            );
        }
        cuts.trim();
        assert_eq!(cuts.len(), 2);
        frame(&mut cuts, key(), canvas(), (0.0, 0.0));
        assert_eq!(cuts.len(), 1, "ranks 1 and 2 were not asked for again");
        assert!(cuts.path(1, 0, (0.0, 0.0)).is_none());
        assert!(cuts.path(3, 1, (0.0, 0.0)).is_none(), "it has one set");
    }
}
