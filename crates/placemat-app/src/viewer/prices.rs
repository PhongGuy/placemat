//! A per-zoom cache of each visible set's walk, so a pan frame prices sets without walking them.
//!
//! A walk's curves, L1 length and box relative to the item origin do not change with a pan, so
//! one entry per set holds until the scene, the zoom or the device scale changes.

use std::collections::HashMap;

use placemat_core::scene::Rect;

use crate::viewer::budget::path_cost_near;

/// The relative headroom a cached L1 length is priced with. The length is the same at every pan;
/// the margin covers f64 rounding that flips its listing count at an exact cell multiple.
pub(crate) const L1_EPS: f64 = 1e-9;

/// What every entry was walked under: the scene generation, the zoom and the device scale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Key {
    generation: u64,
    zoom: u64,
    scale: u64,
}

impl Key {
    /// The key for walks of the scene at `generation` under `zoom` and `scale`, compared bitwise.
    pub(crate) fn new(generation: u64, zoom: f64, scale: f64) -> Self {
        Key {
            generation,
            zoom: zoom.to_bits(),
            scale: scale.to_bits(),
        }
    }
}

/// Which of an item's set lists a slot indexes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum List {
    /// The rough sets, painted at Full.
    Rough,
    /// The outline sets, painted at Full or Simple.
    Outline,
}

/// One set of one item: the item's paint rank, the list and the set's index in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Slot {
    rank: u32,
    list: List,
    index: u32,
}

impl Slot {
    /// The slot of set `index` in `list` of the item at `rank`.
    pub(crate) fn new(rank: u32, list: List, index: u32) -> Self {
        Slot { rank, list, index }
    }
}

/// One set's walk: curves, device L1 length and device box relative to `anchor`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Entry {
    curves: u64,
    l1: f64,
    rel: Rect,
}

impl Entry {
    /// `bounds` (device px) is stored relative to `anchor`, the item origin in device px.
    pub(crate) fn new(curves: u64, bounds: Rect, l1: f64, anchor: (f64, f64)) -> Self {
        let (ax, ay) = anchor;
        let rel = Rect::new(
            bounds.x0 - ax,
            bounds.y0 - ay,
            bounds.x1 - ax,
            bounds.y1 - ay,
        );
        Entry { curves, l1, rel }
    }

    /// The set's instance bytes with its item origin at `anchor`, priced anchor-free so a
    /// translation error under a pixel never undercuts a fresh walk.
    pub(crate) fn bytes(&self, anchor: (f64, f64), clip: Rect) -> u64 {
        let (ax, ay) = anchor;
        let r = self.rel;
        let bounds = Rect::new(r.x0 + ax, r.y0 + ay, r.x1 + ax, r.y1 + ay);
        path_cost_near(self.curves, bounds, self.l1 * (1.0 + L1_EPS), clip)
    }
}

/// The walks of every set priced under the current key. It grows over pans until the key
/// changes, so it holds at most one entry per set of the board.
#[derive(Debug, Default)]
pub(crate) struct PriceCache {
    key: Option<Key>,
    sets: HashMap<Slot, Entry>,
}

impl PriceCache {
    /// Clears every entry when `key` differs from the last one.
    pub(crate) fn begin(&mut self, key: Key) {
        if self.key != Some(key) {
            self.sets.clear();
            self.key = Some(key);
        }
    }

    /// The entry for `slot`, from `fill` on a miss.
    pub(crate) fn entry(&mut self, slot: Slot, fill: impl FnOnce() -> Entry) -> Entry {
        *self.sets.entry(slot).or_insert_with(fill)
    }

    /// How many sets hold an entry.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.sets.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::viewer::budget::path_cost_near;

    #[test]
    fn an_entry_moves_with_its_anchor() {
        let e = Entry::new(
            4,
            Rect::new(110.0, 220.0, 270.0, 380.0),
            320.0,
            (100.0, 200.0),
        );
        let clip = Rect::new(0.0, 0.0, 2560.0, 1600.0);
        let l1 = 320.0 * (1.0 + L1_EPS);
        let at = |x0, y0| Rect::new(x0, y0, x0 + 160.0, y0 + 160.0);
        assert_eq!(
            e.bytes((100.0, 200.0), clip),
            path_cost_near(4, at(110.0, 220.0), l1, clip)
        );
        assert_eq!(
            e.bytes((-900.0, 200.0), clip),
            path_cost_near(4, at(-890.0, 220.0), l1, clip)
        );
    }

    #[test]
    fn a_new_key_clears_every_entry_and_a_hit_never_walks() {
        let mut cache = PriceCache::default();
        let slot = Slot::new(0, List::Rough, 0);
        let entry = Entry::new(1, Rect::new(0.0, 0.0, 1.0, 1.0), 1.0, (0.0, 0.0));
        cache.begin(Key::new(1, 1.0, 2.0));
        let mut fills = 0;
        for _ in 0..2 {
            cache.entry(slot, || {
                fills += 1;
                entry
            });
        }
        assert_eq!(fills, 1, "a hit does not walk");
        cache.begin(Key::new(1, 1.0, 2.0));
        assert_eq!(cache.len(), 1, "the same key keeps it");
        for key in [
            Key::new(2, 1.0, 2.0),
            Key::new(2, 1.5, 2.0),
            Key::new(2, 1.5, 1.0),
        ] {
            cache.entry(slot, || entry);
            cache.begin(key);
            assert_eq!(cache.len(), 0, "{key:?} clears");
        }
    }

    #[test]
    fn an_entry_is_48_bytes() {
        assert_eq!(
            std::mem::size_of::<Entry>(),
            48,
            "the memory bound assumes it"
        );
    }
}
