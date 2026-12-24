//! A per-zoom cache of each visible set's walk, so a pan frame prices sets without walking them.
//!
//! A walk's curves, L1 length and box relative to the item origin do not change with a pan, so
//! one entry per set holds until the scene, the zoom or the device scale changes. Beside each
//! entry sit its subpaths' records, walked only once the set crosses the canvas edge, so a set
//! far larger than the canvas prices only the subpaths that reach it. The arenas are indexed by
//! paint rank: 72 B per set plus 56 B per subpath plus 32 B per rank, with at most 32 MiB of
//! records per cache.

use placemat_core::scene::Rect;

use crate::viewer::budget::{
    Bracket, CULL_PX, NEAR_PX, PathCost, bracket, path_cost_near, path_cost_near_in,
};

/// The relative headroom a cached L1 length is priced with. The length is the same at every pan;
/// the margin covers f64 rounding that flips its listing count at an exact cell multiple.
pub(crate) const L1_EPS: f64 = 1e-9;

/// The most bytes of subpath records one price cache holds. A set whose records would pass it
/// keeps none, so it is not culled and prices on its whole box.
pub(crate) const RECORDS_MAX_BYTES: usize = 32 << 20;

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

/// Which of an item's three set lists is priced; the discriminant is its column in the index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum List {
    /// The rough sets but the fill lines, painted at Full.
    Rough = 0,
    /// The outline sets, painted at Full or Simple.
    Outline = 1,
    /// The fill lines, painted at Full under the rough sets.
    Fill = 2,
}

/// Where one list's entries, or one entry's records, sit in the arena. `EMPTY` marks a list not
/// yet walked or a set walked without records; `PENDING` a set whose records are not yet walked.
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
    const PENDING: Span = Span {
        start: u32::MAX,
        len: 1,
    };

    /// The span of `len` entries from `start`, or `None` when it does not fit u32 or its start
    /// would read as the empty marker.
    fn of(start: usize, len: usize) -> Option<Span> {
        let start = u32::try_from(start).ok().filter(|s| *s != u32::MAX)?;
        let len = u32::try_from(len).ok()?;
        Some(Span { start, len })
    }
}

/// What the cache holds for the item at one paint rank.
#[derive(Clone, Copy, Debug)]
struct Row {
    /// Each list's entries, by `List` discriminant.
    lists: [Span; 3],
    /// The subpaths of the item's fill lines; None until a frame asks.
    fill_subpaths: Option<u32>,
}

impl Row {
    const EMPTY: Row = Row {
        lists: [Span::EMPTY; 3],
        fill_subpaths: None,
    };
}

/// One set's walk: curves, device L1 length, device box relative to `anchor`, the cell
/// bracket of a box that size and the dash pattern its length decides, which a pan never changes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Entry {
    curves: u64,
    l1: f64,
    rel: Rect,
    bracket: Option<Bracket>,
    records: Span,
    /// `[on, off]`, or `[0, 0]` for none: no pattern has a zero period, and it packs in 8 B.
    dash: [f32; 2],
}

/// `bounds` moved from item-relative to absolute by `anchor`.
fn moved(rel: Rect, anchor: (f64, f64)) -> Rect {
    let (ax, ay) = anchor;
    Rect::new(rel.x0 + ax, rel.y0 + ay, rel.x1 + ax, rel.y1 + ay)
}

/// `bounds` moved from absolute to relative to `anchor`.
fn relative(bounds: Rect, anchor: (f64, f64)) -> Rect {
    moved(bounds, (-anchor.0, -anchor.1))
}

/// Whether `bounds`, grown by CULL_PX on each side, meets `clip` (edges inclusive).
pub(crate) fn touches(bounds: Rect, clip: Rect) -> bool {
    bounds.x0 - CULL_PX <= clip.x1
        && bounds.x1 + CULL_PX >= clip.x0
        && bounds.y0 - CULL_PX <= clip.y1
        && bounds.y1 + CULL_PX >= clip.y0
}

/// Whether `bounds`, grown by CULL_PX on each side, lies wholly inside `clip`.
pub(crate) fn within(bounds: Rect, clip: Rect) -> bool {
    bounds.x0 - CULL_PX >= clip.x0
        && bounds.x1 + CULL_PX <= clip.x1
        && bounds.y0 - CULL_PX >= clip.y0
        && bounds.y1 + CULL_PX <= clip.y1
}

/// Whether `bounds` is finite and, grown by CULL_PX, not wholly inside `clip`: the sets whose
/// subpaths are worth culling.
pub(crate) fn crosses(bounds: Rect, clip: Rect) -> bool {
    [bounds.x0, bounds.y0, bounds.x1, bounds.y1]
        .iter()
        .all(|v| v.is_finite())
        && !within(bounds, clip)
}

/// One subpath's walk: curves, device L1, device box relative to the item anchor, and the
/// index into the set's unthinned ops at which its run opens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Record {
    curves: u64,
    l1: f64,
    rel: Rect,
    start: u32,
}

impl Record {
    /// `bounds` (device px) is stored relative to `anchor`, the item origin in device px.
    pub(crate) fn new(curves: u64, bounds: Rect, l1: f64, anchor: (f64, f64), start: u32) -> Self {
        Record {
            curves,
            l1,
            rel: relative(bounds, anchor),
            start,
        }
    }

    /// The box relative to the item anchor.
    #[cfg(test)]
    pub(crate) fn rel(&self) -> Rect {
        self.rel
    }
}

impl Entry {
    /// `bounds` (device px) is stored relative to `anchor`, the item origin in device px.
    pub(crate) fn new(curves: u64, bounds: Rect, l1: f64, anchor: (f64, f64)) -> Self {
        let rel = relative(bounds, anchor);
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
            records: Span::PENDING,
            dash: [0.0; 2],
        }
    }

    /// The entry with `dash`, the pattern the set strokes with, held for every later frame.
    pub(crate) fn with_dash(self, dash: Option<[f32; 2]>) -> Self {
        Entry {
            dash: dash.unwrap_or([0.0; 2]),
            ..self
        }
    }

    /// The pattern `with_dash` was given.
    pub(crate) fn dash(&self) -> Option<[f32; 2]> {
        (self.dash != [0.0; 2]).then_some(self.dash)
    }

    /// The walk's curves, L1, relative box and dash as raw bits, for bit-for-bit tests.
    #[cfg(test)]
    pub(crate) fn bits(&self) -> (u64, u64, [u64; 4], [u32; 2]) {
        let r = self.rel;
        (
            self.curves,
            self.l1.to_bits(),
            [r.x0, r.y0, r.x1, r.y1].map(f64::to_bits),
            self.dash.map(f32::to_bits),
        )
    }

    /// The box relative to the item anchor.
    #[cfg(test)]
    pub(crate) fn rel(&self) -> Rect {
        self.rel
    }

    /// The set's price with its item origin at `anchor`, priced anchor-free so a translation
    /// error under a pixel never undercuts a fresh walk.
    pub(crate) fn cost(&self, anchor: (f64, f64), clip: Rect) -> PathCost {
        let bounds = moved(self.rel, anchor);
        let l1 = self.l1 * (1.0 + L1_EPS);
        path_cost_near_in(self.curves, bounds, l1, clip, self.bracket)
    }
}

/// Where a fill pushes each set: its whole-set entry, then its records in subpath order.
pub(crate) struct Sets<'a> {
    entries: &'a mut Vec<Entry>,
    records: &'a mut Vec<Record>,
    cap: usize,
}

impl Sets<'_> {
    /// Pushes `entry` with `records`, its subpaths in order, which mark the set walked; none
    /// leaves its records pending until `PriceCache::costs` walks them.
    pub(crate) fn push(&mut self, mut entry: Entry, records: impl IntoIterator<Item = Record>) {
        let start = self.records.len();
        self.records.extend(records);
        entry.records = match self.records.len() - start {
            0 => Span::PENDING,
            len => record_span(self.records, start, len, self.cap),
        };
        self.entries.push(entry);
    }

    /// Pushes `entry` with `records`, its subpaths in order, as walked: none leaves it pricing
    /// whole for the rest of the key, as a lazy walk that pushes none does. The cap applies.
    pub(crate) fn push_walked(
        &mut self,
        mut entry: Entry,
        records: impl IntoIterator<Item = Record>,
    ) {
        let start = self.records.len();
        self.records.extend(records);
        let len = self.records.len() - start;
        entry.records = record_span(self.records, start, len, self.cap);
        self.entries.push(entry);
    }
}

/// The span of the `len` records pushed from `start`; a span past u32 or an arena past `cap`
/// records drops them all, so the set always prices whole.
fn record_span(records: &mut Vec<Record>, start: usize, len: usize, cap: usize) -> Span {
    match Span::of(start, len) {
        Some(span) if len > 0 && records.len() <= cap => span,
        _ => {
            records.truncate(start);
            Span::EMPTY
        }
    }
}

/// A run of a `Culls` table: `len` entries from `at`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Culled {
    at: u32,
    len: u32,
}

impl Culled {
    /// The set paints whole. Every other value is a run of the table, `len == 0` included:
    /// a set culled to nothing, which paints nothing.
    pub(crate) const WHOLE: Culled = Culled {
        at: u32::MAX,
        len: 0,
    };

    /// The run of `len` entries from `at`; `WHOLE` when `at` or `at + len` does not fit u32
    /// or `at` is `u32::MAX`, so no run is ever mistaken for the whole marker.
    pub(crate) fn run(at: usize, len: usize) -> Culled {
        let fits = |at: usize, len: usize| {
            let at = u32::try_from(at).ok().filter(|&at| at != u32::MAX)?;
            let len = u32::try_from(len).ok()?;
            at.checked_add(len)?;
            Some(Culled { at, len })
        };
        fits(at, len).unwrap_or(Culled::WHOLE)
    }
}

/// One frame's kept subpaths, for every culled set of every item.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Culls {
    /// Kept subpath indices, each culled set's run ascending.
    kept: Vec<u32>,
    /// Where each of `kept` opens in its set's unthinned ops, index for index.
    starts: Vec<u32>,
}

impl Culls {
    /// The kept list `culled` points at; None when the set paints whole.
    pub(crate) fn kept(&self, culled: Culled) -> Option<&[u32]> {
        Self::run(&self.kept, culled)
    }

    /// The kept subpaths' starts, as `kept` gives its list.
    pub(crate) fn starts(&self, culled: Culled) -> Option<&[u32]> {
        Self::run(&self.starts, culled)
    }

    /// `culled`'s run of `table`; None when the set paints whole.
    fn run(table: &[u32], culled: Culled) -> Option<&[u32]> {
        let (at, len) = Self::at_len(culled)?;
        table.get(at as usize..at as usize + len as usize)
    }

    /// Appends one culled set's kept list and starts and returns where they sit; `WHOLE`,
    /// appending nothing, when the table would pass u32, so the set paints whole.
    pub(crate) fn push(&mut self, kept: &[u32], starts: &[u32]) -> Culled {
        let culled = Culled::run(self.kept.len(), kept.len());
        if culled != Culled::WHOLE {
            self.kept.extend_from_slice(kept);
            self.starts.extend_from_slice(starts);
        }
        culled
    }

    /// `culled`'s (at, len), read from `culled` alone; None when the set paints whole.
    fn at_len(culled: Culled) -> Option<(u32, u32)> {
        (culled != Culled::WHOLE).then_some((culled.at, culled.len))
    }

    /// `culled`'s (at, len); None when the set paints whole.
    #[cfg(test)]
    pub(crate) fn span(&self, culled: Culled) -> Option<(u32, u32)> {
        Self::at_len(culled)
    }

    /// Entries in the table.
    #[cfg(test)]
    pub(crate) fn entries(&self) -> usize {
        self.kept.len()
    }

    /// Entries the table holds without reallocating.
    #[cfg(test)]
    pub(crate) fn capacity(&self) -> usize {
        self.kept.capacity()
    }
}

/// The walks of every set priced under the current key, in one arena indexed by paint rank.
/// It grows over pans until the key changes, so it holds at most one entry per set of the
/// board; a new key empties it and keeps its capacity.
#[derive(Debug)]
pub(crate) struct PriceCache {
    key: Option<Key>,
    index: Vec<Row>,
    entries: Vec<Entry>,
    records: Vec<Record>,
    /// The most records the arena holds under one key.
    cap: usize,
    spill: Vec<Entry>,
    /// The last culled set's kept record indices, ascending, reused across sets.
    kept: Vec<u32>,
    /// Where each of `kept` opens in its set's unthinned ops, index for index.
    starts: Vec<u32>,
    /// The kept subpaths of the last planned frame, emptied by `take_culls`.
    culls: Culls,
    /// Records summed by the culled path, so tests can see the fast path read none.
    #[cfg(test)]
    summed: usize,
    /// Sets whose records were walked, so tests can see which ones a frame walked.
    #[cfg(test)]
    walked: usize,
}

impl Default for PriceCache {
    fn default() -> Self {
        PriceCache {
            key: None,
            index: Vec::new(),
            entries: Vec::new(),
            records: Vec::new(),
            cap: RECORDS_MAX_BYTES / size_of::<Record>(),
            spill: Vec::new(),
            kept: Vec::new(),
            starts: Vec::new(),
            culls: Culls::default(),
            #[cfg(test)]
            summed: 0,
            #[cfg(test)]
            walked: 0,
        }
    }
}

impl PriceCache {
    /// A cache holding at most `records` records, for tests that drive the cap over.
    #[cfg(test)]
    pub(crate) fn with_cap(records: usize) -> Self {
        PriceCache {
            cap: records,
            ..PriceCache::default()
        }
    }

    /// The frame's table, emptied with its capacity kept, for `plan` to fill.
    pub(crate) fn take_culls(&mut self) -> Culls {
        let mut c = std::mem::take(&mut self.culls);
        c.kept.clear();
        c.starts.clear();
        c
    }

    /// Hands the filled table back, where `culls` reads it until the next `take_culls`.
    pub(crate) fn hold_culls(&mut self, culls: Culls) {
        self.culls = culls;
    }

    /// The kept subpaths of the last planned frame.
    pub(crate) fn culls(&self) -> &Culls {
        &self.culls
    }

    /// Clears every entry when `key` differs from the last one.
    pub(crate) fn begin(&mut self, key: Key) {
        if self.key != Some(key) {
            self.index.clear();
            self.entries.clear();
            self.records.clear();
            self.key = Some(key);
        }
    }

    /// The entries of `list` of the item at `rank`; on a miss `fill` pushes them, in set order.
    #[cfg(test)]
    pub(crate) fn list(
        &mut self,
        rank: u32,
        list: List,
        fill: impl FnOnce(&mut Sets<'_>),
    ) -> &[Entry] {
        match self.span(rank, list, fill) {
            Some(span) => {
                let start = span.start as usize;
                &self.entries[start..start + span.len as usize]
            }
            None => &self.spill,
        }
    }

    /// One (price, kept and starts, dash) per set of `list` at `anchor` under `clip`, in set
    /// order, filling on a miss as `list` does; the slices live for the call only. A
    /// set wholly on the canvas, without records, with a non-finite box or whose every record
    /// touches the clip prices whole with no kept list. Otherwise only the records that touch
    /// the clip are priced, over the union of their boxes. `walk(i, out)` pushes the records
    /// of the list's `i`th set in subpath order, at most once per set under a key and only when
    /// its moved box crosses the clip; a walk that pushes none leaves the set pricing whole.
    /// `inside` says the item's reach lies wholly inside `clip`: then no set can cross, so none
    /// is tested, walked or culled, and every set prices whole from its entry.
    #[expect(
        clippy::too_many_arguments,
        reason = "the fill, the walk and the reader are three parts of one pass"
    )]
    pub(crate) fn costs(
        &mut self,
        rank: u32,
        list: List,
        anchor: (f64, f64),
        clip: Rect,
        inside: bool,
        fill: impl FnOnce(&mut Sets<'_>),
        mut walk: impl FnMut(usize, &mut Vec<Record>),
        mut each: impl FnMut(PathCost, Option<(&[u32], &[u32])>, Option<[f32; 2]>),
    ) {
        // Copy each entry out by index, so the arena stays free to borrow for its records.
        let span = self.span(rank, list, fill);
        let len = span.map_or(self.spill.len(), |s| s.len as usize);
        for i in 0..len {
            let mut e = match span {
                Some(s) => self.entries[s.start as usize + i],
                None => self.spill[i],
            };
            // A pending set walks on the first frame it crosses the clip, appending its
            // records to the arena's end; spilled sets are never pending.
            if !inside
                && let Some(s) = span
                && e.records == Span::PENDING
                && crosses(moved(e.rel, anchor), clip)
            {
                let start = self.records.len();
                walk(i, &mut self.records);
                let len = self.records.len() - start;
                e.records = record_span(&mut self.records, start, len, self.cap);
                self.entries[s.start as usize + i].records = e.records;
                #[cfg(test)]
                {
                    self.walked += 1;
                }
            }
            let (cost, culled) = if inside {
                (e.cost(anchor, clip), false)
            } else {
                self.cost_of(&e, anchor, clip)
            };
            let kept = culled.then_some((self.kept.as_slice(), self.starts.as_slice()));
            each(cost, kept, e.dash());
        }
    }

    /// The price of one set, culled to the records that touch `clip` when some do not; true
    /// when culled, with the kept records' indices and starts left in `kept` and `starts`.
    fn cost_of(&mut self, e: &Entry, anchor: (f64, f64), clip: Rect) -> (PathCost, bool) {
        let held = e.records != Span::EMPTY && e.records != Span::PENDING;
        if !held || !crosses(moved(e.rel, anchor), clip) {
            return (e.cost(anchor, clip), false);
        }
        let start = e.records.start as usize;
        let records = &self.records[start..start + e.records.len as usize];
        // Decide before collecting, so a crossing set whose records all touch allocates nothing.
        let touching = |r: &Record| touches(moved(r.rel, anchor), clip);
        if records.iter().all(touching) {
            return (e.cost(anchor, clip), false);
        }
        let (kept, starts) = (&mut self.kept, &mut self.starts);
        kept.clear();
        starts.clear();
        for (i, r) in (0_u32..).zip(records).filter(|(_, r)| touching(r)) {
            kept.push(i);
            starts.push(r.start);
        }
        #[cfg(test)]
        {
            self.summed += kept.len();
        }
        let mut sum: Option<(u64, f64, Rect)> = None;
        for &i in kept.iter() {
            let r = &records[i as usize];
            let b = moved(r.rel, anchor);
            sum = Some(match sum {
                None => (r.curves, r.l1, b),
                Some((c, l, u)) => (c.saturating_add(r.curves), l + r.l1, u.union(&b)),
            });
        }
        let cost = match sum {
            None => PathCost::new(0, 0),
            Some((curves, l1, union)) => path_cost_near(curves, union, l1 * (1.0 + L1_EPS), clip),
        };
        (cost, true)
    }

    /// The span of `list` of the item at `rank`, filling on a miss; `None` when the walk was
    /// too large to store and sits in the spill instead.
    fn span(&mut self, rank: u32, list: List, fill: impl FnOnce(&mut Sets<'_>)) -> Option<Span> {
        let (r, l) = (rank as usize, list as usize);
        let held = self
            .index
            .get(r)
            .map(|row| row.lists[l])
            .filter(|s| s.start != u32::MAX);
        if held.is_some() {
            return held;
        }
        let (start, records) = (self.entries.len(), self.records.len());
        fill(&mut Sets {
            entries: &mut self.entries,
            records: &mut self.records,
            cap: self.cap,
        });
        let Some(span) = Span::of(start, self.entries.len() - start) else {
            // Past u32 the span cannot be stored: hand back this walk, whole, and keep nothing.
            self.records.truncate(records);
            self.spill.clear();
            self.spill
                .extend(self.entries.drain(start..).map(|e| Entry {
                    records: Span::EMPTY,
                    ..e
                }));
            return None;
        };
        self.row(r).lists[l] = span;
        Some(span)
    }

    /// The index row at `rank`, added empty when the index does not reach it yet.
    fn row(&mut self, rank: usize) -> &mut Row {
        // Ranks are dense paint indices, so the index grows to at most the item count.
        if self.index.len() <= rank {
            self.index.resize(rank + 1, Row::EMPTY);
        }
        &mut self.index[rank]
    }

    /// The subpath count of the fill of the item at `rank`, asked of `count` once per key.
    pub(crate) fn fill_subpaths(&mut self, rank: u32, count: impl FnOnce() -> u32) -> u32 {
        let row = self.row(rank as usize);
        *row.fill_subpaths.get_or_insert_with(count)
    }

    /// How many sets hold an entry.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    /// How many records the culled path has summed.
    #[cfg(test)]
    pub(crate) fn summed(&self) -> usize {
        self.summed
    }

    /// How many sets have walked their records lazily, in `costs`, since the cache was made;
    /// a set walked by its fill is not counted.
    #[cfg(test)]
    pub(crate) fn walked(&self) -> usize {
        self.walked
    }

    /// How many records are held.
    #[cfg(test)]
    pub(crate) fn records(&self) -> usize {
        self.records.len()
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::{
        Just, ProptestConfig, Strategy, prop_assert, prop_assume, prop_oneof, proptest,
    };

    use super::*;
    use crate::viewer::budget::{CULL_PX, NEAR_PX, PathCost, path_cost, path_cost_near};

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
    fn a_run_past_u32_paints_whole() {
        let max = u32::MAX as usize;
        assert_eq!(Culled::run(max + 1, 0), Culled::WHOLE, "a start past u32");
        assert_eq!(Culled::run(0, max + 1), Culled::WHOLE, "a len past u32");
        assert_eq!(Culled::run(max - 1, 2), Culled::WHOLE, "an end past u32");
        assert_ne!(
            Culled::run(max - 2, 1),
            Culled::WHOLE,
            "the last run that fits"
        );
        let mut culls = Culls::default();
        assert_eq!(
            culls.push(&[5], &[9]),
            Culled::run(0, 1),
            "push answers what run answers"
        );
    }

    #[test]
    fn no_run_starts_at_the_whole_marker() {
        let max = u32::MAX as usize;
        assert_eq!(
            Culled::run(max, 0),
            Culled::WHOLE,
            "an empty run at u32::MAX is whole"
        );
        for at in [0, 1, max - 1] {
            let run = Culled::run(at, 0);
            assert_ne!(run, Culled::WHOLE, "at {at}");
            assert_eq!(
                Culls::default().span(run).map(|(a, _)| a as usize),
                Some(at)
            );
        }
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
                out.push(entry, []);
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
            cache.list(0, List::Rough, |out| out.push(entry, []));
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
        let high = cache.list(7, List::Outline, |out| {
            out.push(entry(1), []);
            out.push(entry(2), []);
        });
        assert_eq!(
            high,
            [entry(1), entry(2)],
            "a miss returns what fill pushed"
        );
        let low = cache.list(2, List::Outline, |out| out.push(entry(3), []));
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
        cache.list(0, List::Outline, |out| out.push(entry(1), []));
        let mut fills = 0;
        let rough = cache
            .list(0, List::Rough, |out| {
                fills += 1;
                out.push(entry(2), []);
                out.push(entry(3), []);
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
        let record = Record::new(1, Rect::new(0.0, 0.0, 1.0, 1.0), 1.0, (0.0, 0.0), 0);
        for rank in 0..64 {
            cache.list(rank, List::Rough, |out| out.push(entry(1), [record]));
        }
        let held = (
            cache.index.capacity(),
            cache.entries.capacity(),
            cache.records.capacity(),
        );
        cache.begin(Key::new(1, 1.5, 1.0));
        assert_eq!(cache.len(), 0, "the new key clears");
        assert_eq!(cache.records(), 0, "the new key clears the records");
        assert_eq!(
            (
                cache.index.capacity(),
                cache.entries.capacity(),
                cache.records.capacity()
            ),
            held,
            "a re-key reuses every Vec"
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

    /// A 2560 x 1600 canvas in device px.
    const CLIP: (f64, f64, f64, f64) = (0.0, 0.0, 2560.0, 1600.0);

    fn clip() -> Rect {
        Rect::new(CLIP.0, CLIP.1, CLIP.2, CLIP.3)
    }

    #[test]
    fn a_set_inside_the_clip_prices_from_its_entry_and_sums_no_record() {
        let at = (1000.0, 50.0);
        let rec = |curves: u64, x0: f64, x1: f64| {
            Record::new(curves, Rect::new(x0, 100.0, x1, 110.0), 2.0, at, 0)
        };
        let entry = Entry::new(6, Rect::new(100.0, 100.0, 460.0, 110.0), 4.0, at);
        let mut cache = PriceCache::default();
        cache.begin(Key::new(1, 1.0, 2.0));
        let mut got = Vec::new();
        cache.costs(
            0,
            List::Rough,
            at,
            clip(),
            false,
            |s| s.push(entry, [rec(3, 100.0, 150.0), rec(4, 400.0, 460.0)]),
            |_, _| {},
            |c, k, _| got.push((c, k.map(|(k, _)| k.to_vec()))),
        );
        assert_eq!(got, [(entry.cost(at, clip()), None)]);
        assert_eq!(cache.summed(), 0, "the fast path reads no record");
    }

    #[test]
    fn every_price_hands_back_its_entrys_dash_whole_or_culled() {
        let at = (1000.0, 50.0);
        let rec = |x0: f64, x1: f64| Record::new(2, Rect::new(x0, 100.0, x1, 110.0), 2.0, at, 0);
        let pattern = Some([12.0, 15.0]);
        let inside = Entry::new(4, Rect::new(100.0, 100.0, 460.0, 110.0), 4.0, at);
        let past = Entry::new(4, Rect::new(-9000.0, 100.0, 150.0, 110.0), 4.0, at);
        assert_eq!(inside.dash(), None, "a new entry strokes undashed");
        let mut cache = PriceCache::default();
        cache.begin(Key::new(1, 1.0, 2.0));
        let mut got = Vec::new();
        cache.costs(
            0,
            List::Rough,
            at,
            clip(),
            false,
            |s| {
                s.push(inside.with_dash(pattern), [rec(100.0, 150.0)]);
                s.push(
                    past.with_dash(pattern),
                    [rec(-9000.0, -8000.0), rec(100.0, 150.0)],
                );
                s.push(past, [rec(-9000.0, -8000.0), rec(100.0, 150.0)]);
            },
            |_, _| {},
            |_, k, d| got.push((k.is_some(), d)),
        );
        assert_eq!(got, [(false, pattern), (true, pattern), (true, None)]);
    }

    #[test]
    fn a_set_past_the_clip_prices_only_the_records_that_touch_it() {
        let at = (1000.0, 50.0);
        let rec = |curves: u64, x0: f64, x1: f64| {
            Record::new(
                curves,
                Rect::new(x0, 100.0, x1, 110.0),
                2.0 * curves as f64,
                at,
                0,
            )
        };
        let off = rec(7, -9000.0, -8000.0);
        let on = rec(3, 100.0, 150.0);
        let band = rec(5, -21.0, -(CULL_PX - 0.25));
        let past = rec(2, -30.0, -(CULL_PX + 0.25));
        let entry = Entry::new(17, Rect::new(-9000.0, 100.0, 150.0, 110.0), 34.0, at);
        let mut cache = PriceCache::default();
        cache.begin(Key::new(1, 1.0, 2.0));
        let mut got = Vec::new();
        cache.costs(
            0,
            List::Rough,
            at,
            clip(),
            false,
            |s| s.push(entry, [off, on, band, past]),
            |_, _| {},
            |c, k, _| got.push((c, k.map(|(k, _)| k.to_vec()))),
        );
        let union = Rect::new(-21.0, 100.0, 150.0, 110.0);
        let l1 = (6.0 + 10.0) * (1.0 + L1_EPS);
        assert_eq!(
            got,
            [(path_cost_near(8, union, l1, clip()), Some(vec![1, 2]))]
        );
        assert_eq!(cache.summed(), 2, "only the kept records are summed");
        // Straddling, but every record touches: the fast path, with nothing summed.
        let mut wide = PriceCache::default();
        wide.begin(Key::new(1, 1.0, 2.0));
        let straddle = Entry::new(8, Rect::new(-21.0, 100.0, 150.0, 110.0), 16.0, at);
        got.clear();
        wide.costs(
            0,
            List::Rough,
            at,
            clip(),
            false,
            |s| s.push(straddle, [on, band]),
            |_, _| {},
            |c, k, _| got.push((c, k.map(|(k, _)| k.to_vec()))),
        );
        assert_eq!(got, [(straddle.cost(at, clip()), None)]);
        assert_eq!(wide.summed(), 0, "all kept: no record is summed");
        // Panned far left, nothing touches: nothing paints and nothing is priced.
        got.clear();
        cache.costs(
            0,
            List::Rough,
            (at.0 - 1.0e6, at.1),
            clip(),
            false,
            |_| panic!("held"),
            |_, _| {},
            |c, k, _| got.push((c, k.map(|(k, _)| k.to_vec()))),
        );
        assert_eq!(got, [(PathCost::new(0, 0), Some(vec![]))]);
        // A non-finite anchor keeps today's answer, which degrades the item.
        got.clear();
        cache.costs(
            0,
            List::Rough,
            (f64::NAN, at.1),
            clip(),
            false,
            |_| panic!("held"),
            |_, _| {},
            |c, k, _| got.push((c, k.map(|(k, _)| k.to_vec()))),
        );
        assert_eq!(got, [(PathCost::MAX, None)]);
    }

    #[test]
    fn a_culled_set_hands_over_each_kept_subpath_start() {
        let at = (1000.0, 50.0);
        let rec = |curves: u64, x0: f64, x1: f64, start: u32| {
            Record::new(curves, Rect::new(x0, 100.0, x1, 110.0), 2.0, at, start)
        };
        let entry = Entry::new(15, Rect::new(-9000.0, 100.0, 150.0, 110.0), 6.0, at);
        let records = [
            rec(7, -9000.0, -8000.0, 0),
            rec(3, 100.0, 150.0, 12),
            rec(5, 0.0, 40.0, 30),
        ];
        let mut cache = PriceCache::default();
        cache.begin(Key::new(1, 1.0, 2.0));
        let mut got = Vec::new();
        cache.costs(
            0,
            List::Rough,
            at,
            clip(),
            false,
            |s| s.push(entry, records),
            |_, _| {},
            |_, k, _| got.push(k.map(|(k, s)| (k.to_vec(), s.to_vec()))),
        );
        assert_eq!(got, [Some((vec![1, 2], vec![12, 30]))]);
    }

    #[test]
    fn a_set_walks_its_records_only_when_it_crosses_the_clip_and_once_per_key() {
        let at = (1000.0, 50.0);
        let rec = |curves: u64, x0: f64, x1: f64, start: u32| {
            Record::new(curves, Rect::new(x0, 100.0, x1, 110.0), 2.0, at, start)
        };
        let inside = Entry::new(3, Rect::new(100.0, 100.0, 150.0, 110.0), 2.0, at);
        let crossing = Entry::new(10, Rect::new(-9000.0, 100.0, 150.0, 110.0), 4.0, at);
        let mut cache = PriceCache::default();
        cache.begin(Key::new(1, 1.0, 2.0));
        let mut walks = Vec::new();
        let mut got = Vec::new();
        for _ in 0..2 {
            cache.costs(
                0,
                List::Rough,
                at,
                clip(),
                false,
                |s| {
                    s.push(inside, []);
                    s.push(crossing, []);
                },
                |i, out| {
                    walks.push(i);
                    out.extend([rec(7, -9000.0, -8000.0, 0), rec(3, 100.0, 150.0, 4)]);
                },
                |_, k, _| got.push(k.map(|(k, s)| (k.to_vec(), s.to_vec()))),
            );
        }
        assert_eq!(
            walks,
            [1],
            "only the crossing set walks, and only on its first frame"
        );
        assert_eq!(cache.records(), 2);
        let culled = Some((vec![1], vec![4]));
        assert_eq!(got, [None, culled.clone(), None, culled]);
    }

    #[test]
    fn touches_holds_up_to_cull_px_past_each_edge() {
        let at = |x0: f64| Rect::new(x0, 10.0, x0 + 5.0, 20.0);
        assert!(
            touches(at(-5.0 - CULL_PX), clip()),
            "exactly CULL_PX away still touches"
        );
        assert!(!touches(at(-5.0 - CULL_PX - 1e-6), clip()));
        assert!(touches(at(CLIP.2 + CULL_PX), clip()));
        assert!(!touches(at(CLIP.2 + CULL_PX + 1e-6), clip()));
    }

    #[test]
    fn an_entry_is_72_bytes_and_a_record_56() {
        // The set's dash pattern rides on its entry, 8 B more, so a pan never walks for it.
        assert_eq!(
            std::mem::size_of::<Entry>(),
            72,
            "the memory bound assumes it"
        );
        assert_eq!(
            std::mem::size_of::<Record>(),
            56,
            "the memory bound assumes it"
        );
    }

    /// The reach a pan may use up: the cached box sits a few f64 roundings from the exactly
    /// panned one, under 1e-9 px for anchors below 2^20 px, and the reach is measured from it.
    const PAN_ERR_PX: f64 = 1.0 / 1_048_576.0;

    /// A fresh edge's shift from the exactly panned box, its endpoints drawn as often as the
    /// interior, leaving the pan error inside the reach.
    fn shift() -> impl Strategy<Value = f64> {
        let n = NEAR_PX - PAN_ERR_PX;
        prop_oneof![Just(-n), Just(n), -n..=n]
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
            n0 in shift(), n1 in shift(), n2 in shift(), n3 in shift(),
        ) {
            // Filled at one anchor, read back after a pan of (px, py); the fresh walk finds the
            // moved box with each edge within reach of the box the cache holds.
            let l1 = fill * curves as f64 * (w + h);
            let entry = Entry::new(curves, Rect::new(x0, y0, x0 + w, y0 + h), l1, (ax, ay));
            let (mx, my) = (x0 + px, y0 + py);
            let fresh = Rect::new(mx + n0, my + n1, mx + w + n2, my + h + n3);
            prop_assume!(fresh.x0 <= fresh.x1 && fresh.y0 <= fresh.y1);
            let clip = Rect::new(0.0, 0.0, 2560.0, 1600.0);
            let held = moved(entry.rel(), (ax + px, ay + py));
            let gaps = [held.x0 - fresh.x0, held.y0 - fresh.y0, held.x1 - fresh.x1, held.y1 - fresh.y1];
            prop_assert!(gaps.iter().all(|g| g.abs() <= NEAR_PX), "out of reach by {gaps:?}");
            let cached = entry.cost((ax + px, ay + py), clip);
            let exact = path_cost(curves, fresh, l1, clip);
            prop_assert!(cached.shade >= exact.shade, "cached shade {} < fresh {} for {fresh:?}", cached.shade, exact.shade);
            prop_assert!(cached.bytes >= exact.bytes, "cached bytes {} < fresh {} for {fresh:?}", cached.bytes, exact.bytes);
        }
    }

    #[test]
    fn a_far_anchor_costs_the_reach_its_translation_error() {
        // Filled 8e5 px out and panned back, the cached box lands 2.5e-11 px short of the
        // exactly panned one, so a fresh box a whole NEAR_PX past that one is out of reach
        // and may price a unit higher; a pan error's width inside the reach, it is covered.
        let (curves, w, h) = (1238_u64, 1315.6926444568637_f64, 15220.6461063035_f64);
        let (x0, ax, px) = (
            -1717.8393390980364_f64,
            -803806.7620829882_f64,
            418.3473534386_f64,
        );
        let l1 = 0.6661800673626739 * curves as f64 * (w + h);
        let entry = Entry::new(curves, Rect::new(x0, 0.0, x0 + w, h), l1, (ax, 0.0));
        let held = moved(entry.rel(), (ax + px, 0.0));
        let clip = Rect::new(0.0, 0.0, 2560.0, 1600.0);
        let cached = entry.cost((ax + px, 0.0), clip);
        let mx = x0 + px;
        let at = |n: f64| Rect::new(mx - n, -n, mx + w + n, h - n);

        let past = at(NEAR_PX);
        assert!(past.x1 - held.x1 > NEAR_PX, "{}", past.x1 - held.x1);
        assert_eq!(cached.shade + 1, path_cost(curves, past, l1, clip).shade);

        let fresh = at(NEAR_PX - PAN_ERR_PX);
        assert!(fresh.x1 - held.x1 <= NEAR_PX && held.x0 - fresh.x0 <= NEAR_PX);
        let exact = path_cost(curves, fresh, l1, clip);
        assert!(cached.shade >= exact.shade && cached.bytes >= exact.bytes);
    }

    #[test]
    fn a_set_past_the_record_cap_is_not_culled_and_prices_whole() {
        let at = (1000.0, 50.0);
        let rec = |curves: u64, x0: f64, x1: f64, start: u32| {
            Record::new(curves, Rect::new(x0, 100.0, x1, 110.0), 2.0, at, start)
        };
        let entry = Entry::new(10, Rect::new(-9000.0, 100.0, 150.0, 110.0), 4.0, at);
        let mut cache = PriceCache::with_cap(3);
        cache.begin(Key::new(1, 1.0, 2.0));
        let mut got = Vec::new();
        cache.costs(
            0,
            List::Rough,
            at,
            clip(),
            false,
            |s| {
                s.push(entry, []);
                s.push(entry, []);
            },
            |_, out| out.extend([rec(7, -9000.0, -8000.0, 0), rec(3, 100.0, 150.0, 4)]),
            |c, k, _| got.push((c, k.map(|(k, _)| k.to_vec()))),
        );
        let union = Rect::new(100.0, 100.0, 150.0, 110.0);
        let culled = (
            path_cost_near(3, union, 2.0 * (1.0 + L1_EPS), clip()),
            Some(vec![1]),
        );
        assert_eq!(
            got,
            [culled, (entry.cost(at, clip()), None)],
            "the second set's records would pass the cap"
        );
        assert_eq!(cache.records(), 2, "a set past the cap holds no record");
    }

    #[test]
    fn the_record_cap_is_32_mib() {
        assert_eq!(RECORDS_MAX_BYTES, 32 * 1024 * 1024);
    }

    #[test]
    fn a_set_pushed_walked_without_records_prices_whole_and_never_walks() {
        let at = (1000.0, 50.0);
        let crossing = Entry::new(10, Rect::new(-9000.0, 100.0, 150.0, 110.0), 4.0, at);
        let mut cache = PriceCache::default();
        cache.begin(Key::new(1, 1.0, 2.0));
        let mut got = Vec::new();
        cache.costs(
            0,
            List::Rough,
            at,
            clip(),
            false,
            |s| s.push_walked(crossing, []),
            |_, _| panic!("a walked set never walks again"),
            |c, k, _| got.push((c, k.is_some())),
        );
        assert_eq!(got, [(crossing.cost(at, clip()), false)]);
        assert_eq!((cache.walked(), cache.records()), (0, 0));
    }

    #[test]
    fn an_item_inside_the_clip_never_tests_or_walks_its_sets() {
        let at = (1000.0, 50.0);
        // The entry's own box crosses; `inside` must win, so this pins that no set is tested.
        let crossing = Entry::new(10, Rect::new(-9000.0, 100.0, 150.0, 110.0), 4.0, at);
        let mut cache = PriceCache::default();
        cache.begin(Key::new(1, 1.0, 2.0));
        let mut got = Vec::new();
        cache.costs(
            0,
            List::Rough,
            at,
            clip(),
            true,
            |s| s.push(crossing, []),
            |_, _| panic!("an inside item walks nothing"),
            |c, k, _| got.push((c, k.is_some())),
        );
        assert_eq!(got, [(crossing.cost(at, clip()), false)]);
        assert_eq!(cache.walked(), 0);
    }

    #[test]
    fn an_item_inside_the_clip_prices_held_records_whole_and_sums_none() {
        let at = (1000.0, 50.0);
        let rec = |x0: f64, x1: f64| Record::new(2, Rect::new(x0, 100.0, x1, 110.0), 2.0, at, 0);
        // Held records that would cull with `inside` false: one off the canvas, one on it.
        let crossing = Entry::new(4, Rect::new(-9000.0, 100.0, 150.0, 110.0), 4.0, at);
        let mut cache = PriceCache::default();
        cache.begin(Key::new(1, 1.0, 2.0));
        let mut got = Vec::new();
        cache.costs(
            0,
            List::Rough,
            at,
            clip(),
            true,
            |s| s.push(crossing, [rec(-9000.0, -8000.0), rec(100.0, 150.0)]),
            |_, _| panic!("held records are never walked"),
            |c, k, _| got.push((c, k.is_some())),
        );
        assert_eq!(got, [(crossing.cost(at, clip()), false)]);
        assert_eq!(cache.summed(), 0, "an inside item reads no record");
    }

    #[test]
    fn the_fill_list_fills_apart_from_the_other_two() {
        // A fill may be looked at frames after its outline was priced, under the same key.
        let mut cache = PriceCache::default();
        cache.begin(Key::new(1, 1.0, 1.0));
        cache.list(0, List::Rough, |out| out.push(entry(1), []));
        cache.list(0, List::Outline, |out| out.push(entry(2), []));
        let mut fills = 0;
        for _ in 0..2 {
            let got = cache.list(0, List::Fill, |out| {
                fills += 1;
                out.push(entry(3), []);
            });
            assert_eq!(got, [entry(3)], "Fill holds its own set");
        }
        assert_eq!(fills, 1, "filled once, although both others were held");
        let rough = cache.list(0, List::Rough, |_| panic!("held"));
        assert_eq!(rough, [entry(1)], "Rough is unchanged");
        let outline = cache.list(0, List::Outline, |_| panic!("held"));
        assert_eq!(outline, [entry(2)], "Outline is unchanged");
    }

    #[test]
    fn a_fill_is_counted_once_per_key_and_apart_from_its_entries() {
        let mut cache = PriceCache::default();
        cache.begin(Key::new(1, 1.0, 1.0));
        assert_eq!(cache.fill_subpaths(3, || 40), 40);
        assert_eq!(cache.fill_subpaths(3, || panic!("held")), 40);
        assert_eq!(cache.fill_subpaths(1, || 7), 7, "each rank its own");
        assert_eq!(cache.len(), 0, "counting prices nothing");
        cache.list(3, List::Fill, |out| out.push(entry(1), []));
        assert_eq!(cache.fill_subpaths(3, || panic!("held")), 40);
        cache.begin(Key::new(1, 2.0, 1.0));
        assert_eq!(cache.fill_subpaths(3, || 41), 41, "a new key forgets it");
    }

    #[test]
    fn an_index_row_is_32_bytes() {
        assert_eq!(size_of::<Row>(), 32, "the memory bound assumes it");
    }
}
