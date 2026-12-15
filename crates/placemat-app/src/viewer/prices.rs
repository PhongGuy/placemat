//! A per-zoom cache of each visible set's walk, so a pan frame prices sets without walking them.
//!
//! A walk's curves, L1 length and box relative to the item origin do not change with a pan, so
//! one entry per set holds until the scene, the zoom or the device scale changes. The entries
//! sit in one arena indexed by paint rank: 56 B per set plus 16 B per rank.

use placemat_core::scene::Rect;

use crate::viewer::budget::{Bracket, NEAR_PX, PathCost, bracket, path_cost_near_in};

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

/// Which of an item's two set lists is priced; the discriminant is its column in the index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum List {
    /// The rough sets, painted at Full.
    Rough = 0,
    /// The outline sets, painted at Full or Simple.
    Outline = 1,
}

/// Where one list's entries sit in the arena; `EMPTY` marks a list not yet walked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Span {
    start: u32,
    len: u32,
}

impl Span {
    const EMPTY: Span = Span {
        start: u32::MAX,
        len: 0,
    };

    /// The span of `len` entries from `start`, or `None` when it does not fit u32 or its start
    /// would read as the empty marker.
    fn of(start: usize, len: usize) -> Option<Span> {
        let start = u32::try_from(start).ok().filter(|s| *s != u32::MAX)?;
        let len = u32::try_from(len).ok()?;
        Some(Span { start, len })
    }
}

/// One set's walk: curves, device L1 length, device box relative to `anchor`, and the cell
/// bracket of a box that size, which a pan never changes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Entry {
    curves: u64,
    l1: f64,
    rel: Rect,
    bracket: Option<Bracket>,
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
        let bracket = bracket(
            curves,
            rel.width(),
            rel.height(),
            l1 * (1.0 + L1_EPS),
            NEAR_PX,
        );
        Entry {
            curves,
            l1,
            rel,
            bracket,
        }
    }

    /// The set's price with its item origin at `anchor`, priced anchor-free so a translation
    /// error under a pixel never undercuts a fresh walk.
    pub(crate) fn cost(&self, anchor: (f64, f64), clip: Rect) -> PathCost {
        let (ax, ay) = anchor;
        let r = self.rel;
        let bounds = Rect::new(r.x0 + ax, r.y0 + ay, r.x1 + ax, r.y1 + ay);
        let l1 = self.l1 * (1.0 + L1_EPS);
        path_cost_near_in(self.curves, bounds, l1, clip, self.bracket)
    }
}

/// The walks of every set priced under the current key, in one arena indexed by paint rank.
/// It grows over pans until the key changes, so it holds at most one entry per set of the
/// board; a new key empties it and keeps its capacity.
#[derive(Debug, Default)]
pub(crate) struct PriceCache {
    key: Option<Key>,
    index: Vec<[Span; 2]>,
    entries: Vec<Entry>,
    spill: Vec<Entry>,
}

impl PriceCache {
    /// Clears every entry when `key` differs from the last one.
    pub(crate) fn begin(&mut self, key: Key) {
        if self.key != Some(key) {
            self.index.clear();
            self.entries.clear();
            self.key = Some(key);
        }
    }

    /// The entries of `list` of the item at `rank`; on a miss `fill` pushes them, in set order.
    pub(crate) fn list(
        &mut self,
        rank: u32,
        list: List,
        fill: impl FnOnce(&mut Vec<Entry>),
    ) -> &[Entry] {
        let (r, l) = (rank as usize, list as usize);
        let held = self
            .index
            .get(r)
            .map(|s| s[l])
            .filter(|s| s.start != u32::MAX);
        if let Some(span) = held {
            let start = span.start as usize;
            return &self.entries[start..start + span.len as usize];
        }
        let start = self.entries.len();
        fill(&mut self.entries);
        let Some(span) = Span::of(start, self.entries.len() - start) else {
            // Past u32 the span cannot be stored: hand back this walk and keep nothing.
            self.spill.clear();
            self.spill.extend(self.entries.drain(start..));
            return &self.spill;
        };
        // Ranks are dense paint indices, so the index grows to at most the item count.
        if self.index.len() <= r {
            self.index.resize(r + 1, [Span::EMPTY; 2]);
        }
        self.index[r][l] = span;
        &self.entries[start..]
    }

    /// How many sets hold an entry.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::{Just, ProptestConfig, prop_assert, prop_assume, prop_oneof, proptest};

    use super::*;
    use crate::viewer::budget::{NEAR_PX, path_cost, path_cost_near};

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
            e.cost((100.0, 200.0), clip),
            path_cost_near(4, at(110.0, 220.0), l1, clip)
        );
        assert_eq!(
            e.cost((-900.0, 200.0), clip),
            path_cost_near(4, at(-890.0, 220.0), l1, clip)
        );
    }

    #[test]
    fn a_new_key_clears_every_entry_and_a_hit_never_walks() {
        let mut cache = PriceCache::default();
        let entry = Entry::new(1, Rect::new(0.0, 0.0, 1.0, 1.0), 1.0, (0.0, 0.0));
        cache.begin(Key::new(1, 1.0, 2.0));
        let mut fills = 0;
        for _ in 0..2 {
            cache.list(0, List::Rough, |out| {
                fills += 1;
                out.push(entry);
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
            cache.list(0, List::Rough, |out| out.push(entry));
            cache.begin(key);
            assert_eq!(cache.len(), 0, "{key:?} clears");
        }
    }

    /// An entry told apart from others by its curve count.
    fn entry(curves: u64) -> Entry {
        Entry::new(curves, Rect::new(0.0, 0.0, 1.0, 1.0), 1.0, (0.0, 0.0))
    }

    #[test]
    fn a_list_reads_back_what_its_fill_pushed_in_order() {
        let mut cache = PriceCache::default();
        cache.begin(Key::new(1, 1.0, 1.0));
        // A higher rank first, so the index grows past ranks not yet seen.
        let high = cache.list(7, List::Outline, |out| out.extend([entry(1), entry(2)]));
        assert_eq!(
            high,
            [entry(1), entry(2)],
            "a miss returns what fill pushed"
        );
        let low = cache.list(2, List::Outline, |out| out.push(entry(3)));
        assert_eq!(low, [entry(3)], "a lower rank fills on its own");
        let mut fills = 0;
        let mut read =
            |cache: &mut PriceCache, rank| cache.list(rank, List::Outline, |_| fills += 1).to_vec();
        assert_eq!(
            read(&mut cache, 7),
            [entry(1), entry(2)],
            "rank 7 reads back"
        );
        assert_eq!(read(&mut cache, 2), [entry(3)], "rank 2 reads back");
        assert_eq!(fills, 0, "neither hit walks");
    }

    #[test]
    fn the_two_lists_of_one_rank_fill_independently() {
        // A pan can flip an item between Simple and Full, so Rough may be asked for after
        // Outline under the same key.
        let mut cache = PriceCache::default();
        cache.begin(Key::new(1, 1.0, 1.0));
        cache.list(0, List::Outline, |out| out.push(entry(1)));
        let mut fills = 0;
        let rough = cache
            .list(0, List::Rough, |out| {
                fills += 1;
                out.extend([entry(2), entry(3)]);
            })
            .to_vec();
        assert_eq!(fills, 1, "Rough walks although Outline is held");
        assert_eq!(rough, [entry(2), entry(3)], "Rough holds its own sets");
        let outline = cache.list(0, List::Outline, |_| fills += 1).to_vec();
        assert_eq!(outline, [entry(1)], "Outline is unchanged");
        assert_eq!(fills, 1, "Outline still hits");
    }

    #[test]
    fn an_empty_fill_is_held_as_a_hit() {
        // An element gone from the board fills nothing; that answer holds for the key.
        let mut cache = PriceCache::default();
        cache.begin(Key::new(1, 1.0, 1.0));
        let mut fills = 0;
        for _ in 0..2 {
            let got = cache.list(4, List::Rough, |_| fills += 1);
            assert!(got.is_empty(), "nothing was pushed");
        }
        assert_eq!(fills, 1, "the empty list is walked once");
    }

    #[test]
    fn a_new_key_keeps_the_arena_capacity() {
        let mut cache = PriceCache::default();
        cache.begin(Key::new(1, 1.0, 1.0));
        for rank in 0..64 {
            cache.list(rank, List::Rough, |out| out.push(entry(1)));
        }
        let held = (cache.index.capacity(), cache.entries.capacity());
        cache.begin(Key::new(1, 1.5, 1.0));
        assert_eq!(cache.len(), 0, "the new key clears");
        assert_eq!(
            (cache.index.capacity(), cache.entries.capacity()),
            held,
            "a re-key reuses both Vecs"
        );
    }

    #[test]
    fn a_span_that_does_not_fit_u32_fails_closed() {
        let max = u32::MAX as usize;
        assert_eq!(
            Span::of(0, 3),
            Some(Span { start: 0, len: 3 }),
            "a small span fits"
        );
        assert_eq!(
            Span::of(max - 1, max),
            Some(Span {
                start: u32::MAX - 1,
                len: u32::MAX
            }),
            "the largest start and len fit"
        );
        assert_eq!(Span::of(max, 0), None, "the empty marker is never a start");
        assert_eq!(Span::of(max + 1, 1), None, "a start past u32");
        assert_eq!(Span::of(0, max + 1), None, "a len past u32");
    }

    #[test]
    fn an_entry_is_56_bytes() {
        assert_eq!(
            std::mem::size_of::<Entry>(),
            56,
            "the memory bound assumes it"
        );
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(2048))]
        #[test]
        fn a_cached_shade_covers_the_fresh_one_within_reach(
            curves in 0_u64..5000,
            w in prop_oneof![0.0_f64..64.0, 0.0_f64..2.0e4],
            h in prop_oneof![0.0_f64..64.0, 0.0_f64..2.0e4],
            fill in 0.0_f64..=1.0,
            x0 in -3.0e3_f64..3.0e3, y0 in -3.0e3_f64..3.0e3,
            ax in -1.0e6_f64..1.0e6, ay in -1.0e6_f64..1.0e6,
            px in -3.0e3_f64..3.0e3, py in -3.0e3_f64..3.0e3,
            n0 in prop_oneof![Just(-NEAR_PX), Just(NEAR_PX), -NEAR_PX..=NEAR_PX],
            n1 in prop_oneof![Just(-NEAR_PX), Just(NEAR_PX), -NEAR_PX..=NEAR_PX],
            n2 in prop_oneof![Just(-NEAR_PX), Just(NEAR_PX), -NEAR_PX..=NEAR_PX],
            n3 in prop_oneof![Just(-NEAR_PX), Just(NEAR_PX), -NEAR_PX..=NEAR_PX],
        ) {
            // Filled at one anchor, read back after a pan of (px, py); the fresh walk finds the
            // moved box with each edge within reach.
            let l1 = fill * curves as f64 * (w + h);
            let entry = Entry::new(curves, Rect::new(x0, y0, x0 + w, y0 + h), l1, (ax, ay));
            let (mx, my) = (x0 + px, y0 + py);
            let fresh = Rect::new(mx + n0, my + n1, mx + w + n2, my + h + n3);
            prop_assume!(fresh.x0 <= fresh.x1 && fresh.y0 <= fresh.y1);
            let clip = Rect::new(0.0, 0.0, 2560.0, 1600.0);
            let cached = entry.cost((ax + px, ay + py), clip);
            let exact = path_cost(curves, fresh, l1, clip);
            prop_assert!(cached.shade >= exact.shade, "cached shade {} < fresh {} for {fresh:?}", cached.shade, exact.shade);
            prop_assert!(cached.bytes >= exact.bytes, "cached bytes {} < fresh {} for {fresh:?}", cached.bytes, exact.bytes);
        }
    }
}
