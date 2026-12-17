//! Each painted set's outline held under the price key, so a pan frame only places it.

use std::collections::HashMap;

use gpui_kit::Path;

use crate::viewer::outline::Outline;
use crate::viewer::prices::{Key, List};

/// Which set: paint rank, list, index in that list's painted order.
pub(crate) type Slot = (u32, List, u32);

/// One set's held subpath outlines, each traced the first time it is kept, and its dash bit.
#[derive(Debug, Default)]
pub(crate) struct Parts {
    /// One slot per subpath; None until that subpath is first kept.
    pub(crate) outlines: Vec<Option<Outline>>,
    /// Whether a dashed set has a measured subpath; None until decided.
    pub(crate) measured: Option<bool>,
}

/// The last build: the offset bits and kept list it was placed with, and what it gave.
type Built = ((u32, u32), Option<Box<[u32]>>, Option<Path>);

/// One set's held parts, whether every slot of them is traced, the frame it was last asked
/// for, and its last build (a build that gave nothing is remembered too).
#[derive(Debug)]
struct Held {
    parts: Parts,
    whole: bool,
    frame: u64,
    built: Option<Built>,
}

/// The outlines of the sets painted last frame under one price key, admitted on the key's
/// second frame: a placed path cannot be moved, so filling the cache costs two passes and a
/// key's first frame paints direct instead. A new key empties it and keeps its capacity; under
/// the same key a set not painted in a frame is gone the frame after.
#[derive(Debug, Default)]
pub(crate) struct OutlineCache {
    key: Option<Key>,
    settled: bool,
    frame: u64,
    held: HashMap<Slot, Held>,
    #[cfg(test)]
    builds: usize,
    #[cfg(test)]
    traces: usize,
}

impl OutlineCache {
    /// Starts a frame: a new `key` drops every outline and leaves the frame unsettled; the
    /// same key settles it and drops those not asked for since the previous `begin`.
    pub(crate) fn begin(&mut self, key: Key) {
        self.settled = self.key == Some(key);
        if self.settled {
            let frame = self.frame;
            self.held.retain(|_, h| h.frame == frame);
        } else {
            self.held.clear();
            self.key = Some(key);
        }
        self.frame = self.frame.wrapping_add(1);
    }

    /// `slot`'s path placed at `offset`. An unsettled frame returns `direct()` and holds
    /// nothing. A settled one builds the outlines `kept` picks (None for every subpath), in
    /// index order, calling `trace` on the slot's first ask and whenever a kept outline is
    /// missing; the last build is reused when the offset bits and the kept list both match.
    pub(crate) fn path(
        &mut self,
        slot: Slot,
        offset: (f32, f32),
        kept: Option<&[u32]>,
        trace: impl FnOnce(&mut Parts),
        direct: impl FnOnce() -> Option<Path>,
    ) -> Option<Path> {
        if !self.settled {
            return direct();
        }
        let frame = self.frame;
        let mut fresh = false;
        let held = self.held.entry(slot).or_insert_with(|| {
            fresh = true;
            Held {
                parts: Parts::default(),
                whole: false,
                frame,
                built: None,
            }
        });
        held.frame = frame;
        // Outlines change only in `trace`, so whether every slot is filled is learned there
        // and an unculled set skips the scan on every later ask.
        let outlines = &held.parts.outlines;
        let missing = match kept {
            Some(kept) => kept
                .iter()
                .any(|&i| outlines.get(i as usize).is_none_or(Option::is_none)),
            None => !held.whole,
        };
        if fresh || missing {
            trace(&mut held.parts);
            held.whole = held.parts.outlines.iter().all(Option::is_some);
            // The last build may have dropped an outline this trace filled.
            held.built = None;
        }
        #[cfg(test)]
        {
            self.traces += usize::from(fresh);
        }
        let bits = (offset.0.to_bits(), offset.1.to_bits());
        if let Some((at, list, path)) = &held.built
            && *at == bits
            && list.as_deref() == kept
        {
            return path.clone();
        }
        let outlines = &held.parts.outlines;
        let path = match kept {
            Some(kept) => Outline::build_all(
                kept.iter()
                    .filter_map(|&i| outlines.get(i as usize).and_then(Option::as_ref)),
                offset,
            ),
            None => Outline::build_all(outlines.iter().flatten(), offset),
        };
        held.built = Some((bits, kept.map(Box::from), path.clone()));
        #[cfg(test)]
        {
            self.builds += 1;
        }
        path
    }

    /// How many outlines are held.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.held.len()
    }

    /// How many times an outline was built into a path.
    #[cfg(test)]
    pub(crate) fn builds(&self) -> usize {
        self.builds
    }

    /// How many times an outline was traced.
    #[cfg(test)]
    pub(crate) fn traces(&self) -> usize {
        self.traces
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::viewer::outline::Seg;

    fn square() -> Outline {
        Outline::fill(
            vec![
                Seg::Move(0.0, 0.0),
                Seg::Line(4.0, 0.0),
                Seg::Line(4.0, 4.0),
                Seg::Close,
            ],
            false,
        )
    }

    const A: Slot = (3, List::Rough, 1);
    const B: Slot = (3, List::Rough, 2);

    /// Asks `cache` for `slot` at `offset`, counting traces and direct paints.
    fn ask(
        cache: &mut OutlineCache,
        slot: Slot,
        offset: (f32, f32),
        traces: &Cell<usize>,
        directs: &Cell<usize>,
    ) -> Option<Path> {
        cache.path(
            slot,
            offset,
            None,
            |parts: &mut Parts| {
                traces.set(traces.get() + 1);
                parts.outlines = vec![Some(square())];
            },
            || {
                directs.set(directs.get() + 1);
                square().build(offset)
            },
        )
    }

    /// A cache whose key has held for two frames, so it stores what it traces.
    fn settled(key: Key) -> OutlineCache {
        let mut cache = OutlineCache::default();
        cache.begin(key);
        cache.begin(key);
        cache
    }

    fn one(parts: &mut Parts) {
        parts.outlines = vec![Some(square())];
    }

    fn no_direct() -> Option<Path> {
        panic!("a settled frame paints through the cache")
    }

    #[test]
    fn a_new_key_paints_direct_and_holds_nothing() {
        let (traces, directs) = (Cell::new(0), Cell::new(0));
        let mut cache = OutlineCache::default();
        cache.begin(Key::new(1, 1.0, 2.0));
        let got = ask(&mut cache, A, (10.0, 20.0), &traces, &directs);
        assert_eq!((traces.get(), directs.get()), (0, 1), "direct, not traced");
        assert_eq!((cache.len(), cache.builds(), cache.traces()), (0, 0, 0));
        assert_eq!(
            format!("{got:?}"),
            format!("{:?}", square().build((10.0, 20.0)))
        );
    }

    #[test]
    fn the_second_frame_under_a_key_traces_once_and_the_third_never() {
        let key = Key::new(1, 1.0, 2.0);
        let (traces, directs) = (Cell::new(0), Cell::new(0));
        let mut cache = OutlineCache::default();
        cache.begin(key);
        ask(&mut cache, A, (10.0, 20.0), &traces, &directs);
        assert_eq!((traces.get(), directs.get(), cache.len()), (0, 1, 0));
        cache.begin(key);
        let second = ask(&mut cache, A, (10.0, 20.0), &traces, &directs);
        assert_eq!(
            (traces.get(), directs.get(), cache.len(), cache.builds()),
            (1, 1, 1, 1),
            "the second frame traces and stores once"
        );
        cache.begin(key);
        let third = ask(&mut cache, A, (10.0, 20.0), &traces, &directs);
        assert_eq!(
            (traces.get(), directs.get(), cache.builds()),
            (1, 1, 1),
            "the third frame neither traces nor rebuilds"
        );
        assert_eq!(format!("{second:?}"), format!("{third:?}"));
        assert!(third.is_some());
        assert_eq!(cache.traces(), 1);
    }

    #[test]
    fn a_key_change_mid_streak_goes_back_to_direct_and_drops_what_was_held() {
        let (traces, directs) = (Cell::new(0), Cell::new(0));
        let mut cache = settled(Key::new(1, 1.0, 2.0));
        ask(&mut cache, A, (0.0, 0.0), &traces, &directs);
        ask(&mut cache, B, (0.0, 0.0), &traces, &directs);
        assert_eq!((traces.get(), directs.get(), cache.len()), (2, 0, 2));
        let keys = [
            Key::new(2, 1.0, 2.0),
            Key::new(2, 1.5, 2.0),
            Key::new(2, 1.5, 1.0),
        ];
        for key in keys {
            let (t, d) = (traces.get(), directs.get());
            cache.begin(key);
            assert_eq!(cache.len(), 0, "{key:?} drops what was held");
            ask(&mut cache, A, (0.0, 0.0), &traces, &directs);
            assert_eq!(
                (traces.get(), directs.get()),
                (t, d + 1),
                "{key:?} paints direct"
            );
            assert_eq!(cache.len(), 0, "{key:?} holds nothing");
        }
        cache.begin(Key::new(2, 1.5, 1.0));
        ask(&mut cache, A, (0.0, 0.0), &traces, &directs);
        assert_eq!(
            (traces.get(), cache.len()),
            (3, 1),
            "the key held: admitted again"
        );
    }

    #[test]
    fn frames_under_new_keys_never_trace() {
        let keys = [
            Key::new(1, 1.0, 1.0),
            Key::new(1, 1.5, 1.0),
            Key::new(1, 2.0, 1.0),
            Key::new(1, 2.0, 1.0),
            Key::new(1, 2.5, 1.0),
        ];
        let (traces, directs) = (Cell::new(0), Cell::new(0));
        let mut cache = OutlineCache::default();
        for (frame, key) in keys.into_iter().enumerate() {
            let before = traces.get();
            cache.begin(key);
            ask(&mut cache, A, (frame as f32, 0.0), &traces, &directs);
            ask(&mut cache, B, (frame as f32, 0.0), &traces, &directs);
            let want = if frame == 3 { 2 } else { 0 };
            assert_eq!(traces.get() - before, want, "frame {frame}");
        }
        assert_eq!(directs.get(), 8, "four new-key frames, two sets each");
    }

    #[test]
    fn a_moved_offset_rebuilds_from_the_held_outline() {
        let (traces, directs) = (Cell::new(0), Cell::new(0));
        let mut cache = settled(Key::new(1, 1.0, 2.0));
        ask(&mut cache, A, (10.0, 20.0), &traces, &directs);
        let moved = ask(&mut cache, A, (10.5, 20.0), &traces, &directs);
        assert_eq!((traces.get(), directs.get(), cache.builds()), (1, 0, 2));
        assert_eq!(
            format!("{moved:?}"),
            format!("{:?}", square().build((10.5, 20.0)))
        );
    }

    #[test]
    fn an_outline_not_painted_in_a_frame_is_gone_the_frame_after() {
        let key = Key::new(1, 1.0, 2.0);
        let mut cache = settled(key);
        cache.path(A, (0.0, 0.0), None, one, no_direct);
        cache.path(B, (0.0, 0.0), None, one, no_direct);
        cache.begin(key);
        assert_eq!(cache.len(), 2, "both were painted last frame");
        cache.path(A, (1.0, 0.0), None, |_| panic!("A is held"), no_direct);
        cache.begin(key);
        assert_eq!(cache.len(), 1, "B was not painted last frame");
        let mut traced = false;
        cache.path(
            B,
            (0.0, 0.0),
            None,
            |parts: &mut Parts| {
                traced = true;
                one(parts);
            },
            no_direct,
        );
        assert!(traced, "B traces again");
    }

    #[test]
    fn each_list_and_set_index_holds_its_own_outline() {
        // A pan can flip an item between Full and Simple under one key.
        let (traces, directs) = (Cell::new(0), Cell::new(0));
        let mut cache = settled(Key::new(1, 1.0, 1.0));
        for slot in [
            (0, List::Rough, 0),
            (0, List::Outline, 0),
            (0, List::Rough, 1),
            (1, List::Rough, 0),
        ] {
            ask(&mut cache, slot, (0.0, 0.0), &traces, &directs);
        }
        assert_eq!((traces.get(), cache.len()), (4, 4));
    }

    #[test]
    fn an_outline_that_builds_nothing_is_still_held() {
        let (traces, directs) = (Cell::new(0), Cell::new(0));
        let mut cache = settled(Key::new(1, 1.0, 1.0));
        // `Outline::build` refuses a non-finite place before lyon sees it.
        for _ in 0..2 {
            let got = ask(&mut cache, A, (f32::INFINITY, 0.0), &traces, &directs);
            assert!(got.is_none(), "a non-finite place builds nothing");
        }
        assert_eq!(
            (traces.get(), cache.builds()),
            (1, 1),
            "neither traced nor rebuilt again"
        );
    }

    const FIRST: &[u32] = &[0];
    const BOTH: &[u32] = &[0, 1];

    /// `square` moved 10 px right per index, so each subpath builds differently.
    fn part(i: usize) -> Outline {
        let d = 10.0 * i as f32;
        Outline::fill(
            vec![
                Seg::Move(d, 0.0),
                Seg::Line(d + 4.0, 0.0),
                Seg::Line(d + 4.0, 4.0),
                Seg::Close,
            ],
            false,
        )
    }

    #[test]
    fn builds_follow_the_kept_list() {
        let mut cache = settled(Key::new(1, 1.0, 1.0));
        let trace_both = |parts: &mut Parts| parts.outlines = vec![Some(part(0)), Some(part(1))];
        let first = cache.path(A, (5.0, 5.0), Some(FIRST), trace_both, no_direct);
        assert_eq!(cache.builds(), 1);
        let again = cache.path(A, (5.0, 5.0), Some(FIRST), |_| panic!("held"), no_direct);
        assert_eq!(cache.builds(), 1, "same offset, same kept list: no build");
        assert_eq!(format!("{first:?}"), format!("{again:?}"));
        let wider = cache.path(A, (5.0, 5.0), Some(BOTH), |_| panic!("held"), no_direct);
        assert_eq!(cache.builds(), 2, "same offset, a new kept list: one build");
        assert_eq!(
            format!("{wider:?}"),
            format!(
                "{:?}",
                Outline::build_all([&part(0), &part(1)].into_iter(), (5.0, 5.0))
            )
        );
        cache.path(A, (5.0, 5.0), None, |_| panic!("held"), no_direct);
        assert_eq!(cache.builds(), 3, "None is a kept list of its own");
        cache.path(A, (5.0, 5.0), None, |_| panic!("held"), no_direct);
        assert_eq!(cache.builds(), 3);
    }

    #[test]
    fn a_trace_that_fills_a_missing_outline_is_never_hidden_by_the_last_build() {
        let mut cache = settled(Key::new(1, 1.0, 1.0));
        let first_only = |parts: &mut Parts| parts.outlines = vec![Some(part(0)), None];
        let short = cache.path(A, (0.0, 0.0), Some(BOTH), first_only, no_direct);
        let both = |parts: &mut Parts| parts.outlines = vec![Some(part(0)), Some(part(1))];
        let full = cache.path(A, (0.0, 0.0), Some(BOTH), both, no_direct);
        let want = Outline::build_all([&part(0), &part(1)].into_iter(), (0.0, 0.0));
        assert_ne!(format!("{short:?}"), format!("{want:?}"));
        assert_eq!(
            format!("{full:?}"),
            format!("{want:?}"),
            "rebuilt once filled"
        );
    }

    #[test]
    fn a_newly_kept_subpath_is_traced_once_and_never_again() {
        let mut cache = settled(Key::new(1, 1.0, 1.0));
        let calls = Cell::new(0);
        let fill = |i: usize| {
            let calls = &calls;
            move |parts: &mut Parts| {
                calls.set(calls.get() + 1);
                parts.outlines.resize(2, None);
                parts.outlines[i] = Some(part(i));
            }
        };
        cache.path(A, (0.0, 0.0), Some(FIRST), fill(0), no_direct);
        cache.path(A, (0.0, 0.0), Some(BOTH), fill(1), no_direct);
        cache.path(
            A,
            (3.0, 0.0),
            Some(BOTH),
            |_| panic!("both are held"),
            no_direct,
        );
        assert_eq!(
            (calls.get(), cache.traces()),
            (2, 1),
            "two traces, one slot first traced"
        );
    }

    #[test]
    fn an_unculled_set_traces_once_and_each_new_offset_builds_every_part() {
        let mut cache = settled(Key::new(1, 1.0, 1.0));
        let both = |parts: &mut Parts| parts.outlines = vec![Some(part(0)), Some(part(1))];
        cache.path(A, (0.0, 0.0), None, both, no_direct);
        for x in 1..4_u8 {
            let offset = (f32::from(x), 0.0);
            let got = cache.path(A, offset, None, |_| panic!("held"), no_direct);
            let want = Outline::build_all([&part(0), &part(1)].into_iter(), offset);
            assert_eq!(format!("{got:?}"), format!("{want:?}"), "offset {offset:?}");
        }
        assert_eq!((cache.traces(), cache.builds()), (1, 4));
    }

    #[test]
    fn an_unculled_trace_that_leaves_a_hole_is_traced_again_until_filled() {
        let mut cache = settled(Key::new(1, 1.0, 1.0));
        let calls = Cell::new(0);
        let holed = |parts: &mut Parts| {
            calls.set(calls.get() + 1);
            parts.outlines = vec![Some(part(0)), None];
        };
        cache.path(A, (0.0, 0.0), None, holed, no_direct);
        cache.path(A, (1.0, 0.0), None, holed, no_direct);
        assert_eq!(calls.get(), 2, "a hole reads as missing on every ask");
        let both = |parts: &mut Parts| parts.outlines = vec![Some(part(0)), Some(part(1))];
        let full = cache.path(A, (2.0, 0.0), None, both, no_direct);
        let want = Outline::build_all([&part(0), &part(1)].into_iter(), (2.0, 0.0));
        assert_eq!(
            format!("{full:?}"),
            format!("{want:?}"),
            "built from the filled trace"
        );
        cache.path(A, (3.0, 0.0), None, |_| panic!("whole"), no_direct);
    }
}
