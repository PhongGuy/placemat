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

/// The outlines of the sets painted last frame under one price key. A new key empties it and
/// keeps its capacity; under the same key a set not painted in a frame is gone the frame after.
#[derive(Debug, Default)]
pub(crate) struct OutlineCache {
    key: Option<Key>,
    frame: u64,
    held: HashMap<Slot, Held>,
    #[cfg(test)]
    builds: usize,
}

impl OutlineCache {
    /// Starts a frame: a new `key` drops every outline; the same key drops those not asked for
    /// since the previous `begin`.
    pub(crate) fn begin(&mut self, key: Key) {
        if self.key == Some(key) {
            let frame = self.frame;
            self.held.retain(|_, h| h.frame == frame);
        } else {
            self.held.clear();
            self.key = Some(key);
        }
        self.frame = self.frame.wrapping_add(1);
    }

    /// `slot`'s path placed at `offset`: the held outline, or `trace()` on a miss, built at
    /// `offset`; the very path from last time when `offset` has the same bits.
    pub(crate) fn path(
        &mut self,
        slot: Slot,
        offset: (f32, f32),
        trace: impl FnOnce() -> Outline,
    ) -> Option<Path> {
        let frame = self.frame;
        let held = self.held.entry(slot).or_insert_with(|| Held {
            outline: trace(),
            frame,
            built: None,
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
}

#[cfg(test)]
mod tests {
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

    #[test]
    fn a_hit_never_traces_and_an_exact_repeat_never_rebuilds() {
        let mut cache = OutlineCache::default();
        cache.begin(Key::new(1, 1.0, 2.0));
        let mut traces = 0;
        let first = cache.path(A, (10.0, 20.0), || {
            traces += 1;
            square()
        });
        let again = cache.path(A, (10.0, 20.0), || {
            traces += 1;
            square()
        });
        assert_eq!(traces, 1, "a hit does not trace");
        assert_eq!(cache.builds(), 1, "the same offset reuses the built path");
        assert_eq!(format!("{first:?}"), format!("{again:?}"));
        assert!(first.is_some());
    }

    #[test]
    fn a_moved_offset_rebuilds_from_the_held_outline() {
        let mut cache = OutlineCache::default();
        cache.begin(Key::new(1, 1.0, 2.0));
        let mut traces = 0;
        cache.path(A, (10.0, 20.0), || {
            traces += 1;
            square()
        });
        let moved = cache.path(A, (10.5, 20.0), || {
            traces += 1;
            square()
        });
        assert_eq!((traces, cache.builds()), (1, 2), "one trace, two builds");
        assert_eq!(
            format!("{moved:?}"),
            format!("{:?}", square().build((10.5, 20.0)))
        );
    }

    #[test]
    fn a_new_key_drops_every_outline() {
        let mut cache = OutlineCache::default();
        cache.begin(Key::new(1, 1.0, 2.0));
        cache.path(A, (0.0, 0.0), square);
        for key in [
            Key::new(2, 1.0, 2.0),
            Key::new(2, 1.5, 2.0),
            Key::new(2, 1.5, 1.0),
        ] {
            cache.path(A, (0.0, 0.0), square);
            cache.begin(key);
            assert_eq!(cache.len(), 0, "{key:?} drops it");
        }
    }

    #[test]
    fn an_outline_not_painted_in_a_frame_is_gone_the_frame_after() {
        let key = Key::new(1, 1.0, 2.0);
        let mut cache = OutlineCache::default();
        cache.begin(key);
        cache.path(A, (0.0, 0.0), square);
        cache.path(B, (0.0, 0.0), square);
        cache.begin(key);
        assert_eq!(cache.len(), 2, "both were painted last frame");
        cache.path(A, (1.0, 0.0), || panic!("A is held"));
        cache.begin(key);
        assert_eq!(cache.len(), 1, "B was not painted last frame");
        let mut traced = false;
        cache.path(B, (0.0, 0.0), || {
            traced = true;
            square()
        });
        assert!(traced, "B traces again");
    }

    #[test]
    fn each_list_and_set_index_holds_its_own_outline() {
        // A pan can flip an item between Full and Simple under one key.
        let mut cache = OutlineCache::default();
        cache.begin(Key::new(1, 1.0, 1.0));
        let mut traces = 0;
        for slot in [
            (0, List::Rough, 0),
            (0, List::Outline, 0),
            (0, List::Rough, 1),
            (1, List::Rough, 0),
        ] {
            cache.path(slot, (0.0, 0.0), || {
                traces += 1;
                square()
            });
        }
        assert_eq!((traces, cache.len()), (4, 4));
    }

    #[test]
    fn an_outline_that_builds_nothing_is_still_held() {
        let mut cache = OutlineCache::default();
        cache.begin(Key::new(1, 1.0, 1.0));
        let mut traces = 0;
        // `Outline::build` refuses a non-finite place before lyon sees it.
        for _ in 0..2 {
            let got = cache.path(A, (f32::INFINITY, 0.0), || {
                traces += 1;
                square()
            });
            assert!(got.is_none(), "a non-finite place builds nothing");
        }
        assert_eq!(
            (traces, cache.builds()),
            (1, 1),
            "neither traced nor rebuilt again"
        );
    }
}
