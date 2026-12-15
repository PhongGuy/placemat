//! Each painted set's outline held under the price key, so a pan frame only places it.

use std::collections::HashMap;

use gpui_kit::Path;

use crate::viewer::outline::Outline;
use crate::viewer::prices::{Key, List};

/// Which set: paint rank, list, index in that list's painted order.
pub(crate) type Slot = (u32, List, u32);

/// One held outline, the frame it was last asked for, and the offset bits it last built at
/// with what that built (a build that gave nothing is remembered too).
#[derive(Debug)]
struct Held {
    outline: Outline,
    frame: u64,
    built: Option<((u32, u32), Option<Path>)>,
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
    /// nothing; a settled one builds the held outline, or `trace()` on a miss, at `offset`,
    /// giving the very path from last time when `offset` has the same bits.
    pub(crate) fn path(
        &mut self,
        slot: Slot,
        offset: (f32, f32),
        trace: impl FnOnce() -> Outline,
        direct: impl FnOnce() -> Option<Path>,
    ) -> Option<Path> {
        if !self.settled {
            return direct();
        }
        let frame = self.frame;
        #[cfg(test)]
        let traces = &mut self.traces;
        let held = self.held.entry(slot).or_insert_with(|| {
            #[cfg(test)]
            {
                *traces += 1;
            }
            Held {
                outline: trace(),
                frame,
                built: None,
            }
        });
        held.frame = frame;
        let bits = (offset.0.to_bits(), offset.1.to_bits());
        if let Some((at, path)) = &held.built
            && *at == bits
        {
            return path.clone();
        }
        let path = held.outline.build(offset);
        held.built = Some((bits, path.clone()));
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
            || {
                traces.set(traces.get() + 1);
                square()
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
        cache.path(A, (0.0, 0.0), square, no_direct);
        cache.path(B, (0.0, 0.0), square, no_direct);
        cache.begin(key);
        assert_eq!(cache.len(), 2, "both were painted last frame");
        cache.path(A, (1.0, 0.0), || panic!("A is held"), no_direct);
        cache.begin(key);
        assert_eq!(cache.len(), 1, "B was not painted last frame");
        let mut traced = false;
        cache.path(
            B,
            (0.0, 0.0),
            || {
                traced = true;
                square()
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
}
