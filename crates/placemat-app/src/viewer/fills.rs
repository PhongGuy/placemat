//! Built fill lines, held from frame to frame so an outline scene builds each one once.

use std::collections::HashMap;
#[cfg(test)]
use std::collections::HashSet;
use std::sync::Arc;

use placemat_core::scene::{FillKey, OpSet, Scene};

/// The most bytes of fills a store holds between frames, unless one frame looks at more.
pub(crate) const FILLS_MAX_BYTES: usize = 32 << 20;

/// The bytes of fills built while a board opens. A board with more dense fills than this opens
/// with its topmost ones, and frames build the rest as they look at them.
pub(crate) const PREBUILD_MAX_BYTES: usize = 16 << 20;

/// The fill subpaths a build that failed counts as in the frame that tried it.
pub(crate) const FAILED_SUBPATHS: u64 = 5_000;

/// What each held fill is charged beside its ops, so fills without lines are bounded too.
const HELD_BYTES: usize = size_of::<(FillKey, Held)>() + size_of::<OpSet>();

/// One key's build and when it was last looked at.
#[derive(Clone, Debug)]
struct Held {
    /// None when the build failed.
    lines: Option<Arc<OpSet>>,
    looked: u64,
}

impl Held {
    /// What this fill counts toward the cap.
    fn bytes(&self) -> usize {
        HELD_BYTES + self.lines.as_ref().map_or(0, |set| set.stored_bytes())
    }
}

/// Built fills by key, the least recently looked at dropped first past a byte cap.
#[derive(Clone, Debug)]
pub(crate) struct FillStore {
    held: HashMap<FillKey, Held>,
    /// The sum of `Held::bytes` over `held`.
    bytes: usize,
    cap: usize,
    /// Looks so far; each one stamps its fill, so stamps order fills by last look.
    looks: u64,
    /// `looks` when the frame began: a later stamp was made by this frame.
    begun: u64,
    #[cfg(test)]
    doomed: HashSet<FillKey>,
    #[cfg(test)]
    built: (usize, u64),
}

impl Default for FillStore {
    fn default() -> Self {
        FillStore {
            held: HashMap::new(),
            bytes: 0,
            cap: FILLS_MAX_BYTES,
            looks: 0,
            begun: 0,
            #[cfg(test)]
            doomed: HashSet::new(),
            #[cfg(test)]
            built: (0, 0),
        }
    }
}

impl FillStore {
    /// A store of the fills `scene` left out, built topmost first until they take `max` bytes,
    /// which the last one may pass.
    pub(crate) fn prebuilt(scene: &Scene, max: usize) -> Self {
        let mut store = FillStore::default();
        let Some(all) = scene.bounds() else {
            return store;
        };
        // A frame spends its fill limit from the top down, so the top is what it looks at first.
        let keys: Vec<FillKey> = scene.visible(all).filter_map(|v| v.fill).collect();
        for key in keys.iter().rev() {
            if store.bytes >= max {
                break;
            }
            store.look(key);
        }
        store
    }

    /// Starts a frame: nothing looked at from here on is dropped by the next `trim`.
    pub(crate) fn begin(&mut self) {
        self.begun = self.looks;
    }

    /// Whether `key` was tried and failed to build. Asking about a known failure counts as
    /// looking, so `trim` keeps it while frames still meet it; asking about a built fill does not.
    pub(crate) fn failed(&mut self, key: &FillKey) -> bool {
        let failed = self.held.get(key).is_some_and(|held| held.lines.is_none());
        if failed {
            self.renew(key);
        }
        failed
    }

    /// `key`'s fill lines, built now unless held; None when they fail to build, which is
    /// remembered.
    pub(crate) fn look(&mut self, key: &FillKey) -> Option<Arc<OpSet>> {
        if let Some(held) = self.renew(key) {
            return held.lines.clone();
        }
        let lines = self.build(key).map(Arc::new);
        let held = Held {
            lines: lines.clone(),
            looked: self.looks,
        };
        self.bytes += held.bytes();
        self.held.insert(*key, held);
        lines
    }

    /// Ends a frame: past the cap, drops the least recently looked at first until the rest fit,
    /// but none the frame looked at.
    pub(crate) fn trim(&mut self) {
        if self.bytes <= self.cap {
            return;
        }
        let begun = self.begun;
        let old = self.held.iter().filter(|(_, held)| held.looked <= begun);
        let mut old: Vec<(u64, FillKey)> = old.map(|(key, held)| (held.looked, *key)).collect();
        old.sort_unstable_by_key(|&(looked, _)| looked);
        for (_, key) in old {
            if self.bytes <= self.cap {
                break;
            }
            if let Some(held) = self.held.remove(&key) {
                self.bytes -= held.bytes();
            }
        }
    }

    /// Counts a look, stamping `key`'s fill with it when held.
    fn renew(&mut self, key: &FillKey) -> Option<&Held> {
        self.looks += 1;
        let held = self.held.get_mut(key)?;
        held.looked = self.looks;
        Some(held)
    }

    /// `key`'s lines from the core. Tests can doom a key, since no board is known to fail.
    fn build(&mut self, key: &FillKey) -> Option<OpSet> {
        #[cfg(test)]
        if self.doomed.contains(key) {
            return None;
        }
        let set = key.build()?;
        #[cfg(test)]
        {
            self.built.0 += 1;
            // Each fill subpath is a move and a curve.
            self.built.1 += (set.ops().len() / 2) as u64;
        }
        Some(set)
    }
}

#[cfg(test)]
impl FillStore {
    /// An empty store holding at most `cap` bytes between frames.
    pub(crate) fn with_cap(cap: usize) -> Self {
        FillStore {
            cap,
            ..FillStore::default()
        }
    }

    /// Makes every later build of `key` fail.
    pub(crate) fn doom(&mut self, key: FillKey) {
        self.doomed.insert(key);
    }

    /// Whether `key` is held, built or failed, without counting as a look.
    pub(crate) fn holds(&self, key: &FillKey) -> bool {
        self.held.contains_key(key)
    }

    /// `HELD_BYTES + stored_bytes()` over every held fill, `HELD_BYTES` for a failed one.
    pub(crate) fn bytes(&self) -> usize {
        let sum = self.held.values().map(Held::bytes).sum();
        assert_eq!(self.bytes, sum, "the running total");
        sum
    }

    /// The fills built and their subpaths since the store was made; failed builds count none.
    pub(crate) fn built(&self) -> (usize, u64) {
        self.built
    }
}

#[cfg(test)]
mod tests {
    use placemat_core::board::{Board, load};
    use placemat_core::scene::FixedAdvance;

    use super::*;

    /// `count` hachured 1,000-unit boxes stacked at the origin, "b0" lowest, each its own seed.
    fn stack(count: usize) -> Scene {
        let boxes: String = (0..count)
            .map(|i| {
                format!(
                    "rect \"b{i:03}\" {{\n    at 0 0\n    seed {}\n    size 1000 1000\n    \
                     fill \"#a5d8ff\" style=hachure\n    \
                     stroke \"#1e1e1e\" width=2 roughness=1 dash=solid\n    z \"a1\"\n}}\n",
                    i + 1
                )
            })
            .collect();
        let text = format!("placemat-board version=1\n\n{boxes}");
        let board: Board = load(text.as_bytes()).unwrap().board;
        assert_eq!(board.len(), count);
        Scene::outline(&board, &FixedAdvance::new(0.6, 1.25))
    }

    /// The fill keys of `scene`, lowest first.
    fn keys(scene: &Scene) -> Vec<FillKey> {
        let all = scene.visible(scene.bounds().unwrap());
        all.map(|v| v.fill.unwrap()).collect()
    }

    fn held(store: &FillStore, keys: &[FillKey]) -> Vec<bool> {
        keys.iter().map(|k| store.holds(k)).collect()
    }

    #[test]
    fn a_fill_is_built_once_and_read_back() {
        let keys = keys(&stack(2));
        let mut store = FillStore::default();
        let first = store.look(&keys[0]).unwrap();
        assert!(Some(&*first) == keys[0].build().as_ref(), "the key's lines");
        assert!(Arc::ptr_eq(&first, &store.look(&keys[0]).unwrap()));
        assert_eq!(store.built().0, 1);
        assert_eq!(store.bytes(), HELD_BYTES + first.stored_bytes());
        store.look(&keys[1]).unwrap();
        assert_eq!(store.built().0, 2, "each key its own");
    }

    #[test]
    fn a_full_store_drops_the_least_recently_looked_at_first() {
        assert_eq!(FillStore::default().cap, 32 * 1024 * 1024);
        let keys = keys(&stack(4));
        let one = HELD_BYTES + keys[0].build().unwrap().stored_bytes();
        // Room for two and a half: the four fills differ by a few lines at most.
        let mut store = FillStore::with_cap(one * 5 / 2);
        for key in &keys[..3] {
            store.begin();
            store.look(key);
            store.trim();
        }
        assert_eq!(held(&store, &keys), [false, true, true, false]);
        store.begin();
        store.look(&keys[1]);
        store.look(&keys[3]);
        store.trim();
        assert_eq!(held(&store, &keys), [false, true, false, true]);
        assert!(store.bytes() <= one * 5 / 2, "{}", store.bytes());
    }

    #[test]
    fn no_fill_the_frame_looked_at_is_dropped() {
        let keys = keys(&stack(3));
        let mut store = FillStore::with_cap(0);
        store.begin();
        keys[..2].iter().for_each(|k| drop(store.look(k)));
        store.trim();
        assert_eq!(held(&store, &keys), [true, true, false]);
        store.begin();
        store.look(&keys[1]);
        store.look(&keys[2]);
        store.trim();
        assert_eq!(held(&store, &keys), [false, true, true]);
        store.begin();
        store.trim();
        assert_eq!((held(&store, &keys), store.bytes()), (vec![false; 3], 0));
    }

    #[test]
    fn a_failed_build_is_remembered_and_takes_room() {
        let keys = keys(&stack(2));
        let mut store = FillStore::default();
        store.doom(keys[0]);
        assert!(!store.failed(&keys[0]), "not tried yet");
        assert!(store.look(&keys[0]).is_none());
        assert!(store.failed(&keys[0]));
        assert_eq!(store.bytes(), HELD_BYTES);
        store.look(&keys[1]);
        assert!(!store.failed(&keys[1]));
    }

    #[test]
    fn a_known_failure_is_kept_while_frames_ask_about_it() {
        let keys = keys(&stack(1));
        let mut store = FillStore::with_cap(0);
        store.doom(keys[0]);
        store.begin();
        assert!(store.look(&keys[0]).is_none());
        store.trim();
        for frame in 0..3 {
            store.begin();
            assert!(store.failed(&keys[0]), "frame {frame} would try it again");
            store.trim();
        }
        // A frame that never asks lets it go.
        store.begin();
        store.trim();
        assert!(!store.failed(&keys[0]));
    }

    #[test]
    fn asking_whether_a_built_fill_failed_does_not_keep_it() {
        let keys = keys(&stack(1));
        let mut store = FillStore::with_cap(0);
        store.look(&keys[0]).unwrap();
        store.begin();
        assert!(!store.failed(&keys[0]));
        store.trim();
        assert!(!store.holds(&keys[0]));
    }

    #[test]
    fn a_prebuild_takes_the_topmost_fills_until_its_bytes_are_spent() {
        let scene = stack(5);
        let keys = keys(&scene);
        let one = HELD_BYTES + keys[4].build().unwrap().stored_bytes();
        let store = FillStore::prebuilt(&scene, one + 1);
        assert_eq!(held(&store, &keys), [false, false, false, true, true]);
        assert_eq!(FillStore::prebuilt(&scene, 0).built().0, 0);
        assert_eq!(PREBUILD_MAX_BYTES, 16 * 1024 * 1024);
        let empty = Scene::outline(&Board::new(), &FixedAdvance::new(0.6, 1.25));
        assert_eq!(FillStore::prebuilt(&empty, usize::MAX).bytes(), 0);
    }
}
