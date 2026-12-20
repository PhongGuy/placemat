//! Editing a loaded board: [`Document`] owns the board, its scene and the selection, applies
//! [`Edit`]s as single undo steps, and tracks whether the board differs from its saved state.

mod bind;
pub mod clip;
mod create;
mod handle;
mod history;
mod new_element;
mod pen;
mod resize;
mod style;
mod text;
mod tool;
mod tools;

use std::collections::{BTreeMap, BTreeSet};

pub use bind::{BIND_DISTANCE_PX, bind_target, facing_anchors};
pub use create::{DEFAULT_BOX_SIDE, Style as NewStyle};
pub use handle::{
    EDGE_HANDLE_MIN_PX, Geometry, Handle, LineEnd, OUTLINE_GAP_PX, handle_at, handles,
};
use history::{Change, Entry, History};
pub use new_element::{
    BoxShape, LABEL_FIT_PAD, NewElement, NewElementError, fit_label, new_element,
};
pub use style::{FillSet, Mixed, StylePatch, StyleSummary, style_summary};
pub use text::{TextTarget, editable_text};
pub use tool::*;
pub use tools::{ToolKind, Tools};

use crate::board::{
    Access, ArrowEnd, Board, COORD_MAX, Element, ElementId, End, Kind, LimitReached, Loaded, Point,
};
use crate::scene::{Scene, TextMeasure, anchor, tips};

/// The most undo steps a document keeps.
pub const HISTORY_ENTRIES: usize = 100;

/// The most estimated bytes the undo history keeps, though the newest entry always stays.
pub const HISTORY_BYTES: usize = 64 << 20;

/// One state of a document's board. Ids never repeat within a document, so equal ids mean
/// the same board.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StateId(u64);

impl StateId {
    /// The board as it was loaded.
    pub const LOADED: StateId = StateId(0);
}

/// A change to the board that undo takes back in one step.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Edit {
    /// Moves each listed element by `(dx, dy)` board units. An arrow end bound to a listed
    /// element stays bound; one bound to an element left behind is freed where it was painted.
    Translate {
        /// The elements to move; ids not on the board are skipped.
        ids: Vec<ElementId>,
        /// Rightward offset.
        dx: i32,
        /// Downward offset.
        dy: i32,
    },
    /// Removes each listed element; ids not on the board are skipped.
    Delete {
        /// The elements to remove.
        ids: Vec<ElementId>,
    },
    /// Adds each element; the selection becomes exactly the inserted ids.
    Insert {
        /// The new elements, each with an id not yet on the board.
        elements: Vec<Element>,
    },
    /// Writes new geometry into one element; a geometry that does not fit it changes nothing,
    /// and a binding to a target an arrow cannot bind to is refused.
    Resize {
        /// The element to reshape; an id not on the board is skipped.
        id: ElementId,
        /// Its new box, the new position of one line or arrow end, or an arrow end's binding.
        geometry: Geometry,
    },
    /// Restyles each listed element; ids not on the board are skipped, fields a kind does not
    /// take are ignored, and an element left equal is not recorded.
    Style {
        /// The elements to restyle.
        ids: Vec<ElementId>,
        /// The style fields to write.
        patch: StylePatch,
    },
    /// Sets the content of a free text or the label of a box or arrow to `text`, with "\r\n" and
    /// '\r' stored as '\n'. Text equal to the current one after that normalisation records
    /// nothing; text past the caps of `board::check_text` is refused. Empty or whitespace-only
    /// text deletes a free text as `Delete` would, freeing arrows bound to it, and removes a
    /// box's or arrow's label line, `label ""` included. Ids not on the board and kinds without
    /// text change nothing.
    SetText {
        /// The text, box or arrow being edited.
        id: ElementId,
        /// What the user typed, marked text included.
        text: String,
    },
}

/// Why an edit was refused. A refused edit leaves the document unchanged.
#[non_exhaustive]
#[derive(Debug, thiserror::Error)]
pub enum EditError {
    /// The board's format is newer than this build writes.
    #[error("the board was made by a newer Placemat and is read-only")]
    ReadOnly,
    /// The move would carry `id` past the board's coordinate range.
    #[error("moving {id} would leave the board's coordinate range")]
    OutOfRange {
        /// The first element found out of range.
        id: ElementId,
    },
    /// The edit would break a board limit.
    #[error(transparent)]
    Limit(#[from] LimitReached),
    /// An inserted id is already on the board, or repeats within the insert.
    #[error("an element with id {id} already exists")]
    Exists {
        /// The first id found taken.
        id: ElementId,
    },
    /// The arrow cannot bind there: the target is missing, is an arrow, line or freehand,
    /// is the arrow itself, or is already its other end's target.
    #[error("an arrow cannot bind to that element")]
    Unbindable,
}

/// The selected elements, in id order.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection(BTreeSet<ElementId>);

impl Selection {
    /// The selected ids, in id order.
    pub fn iter(&self) -> impl Iterator<Item = &ElementId> {
        self.0.iter()
    }

    /// Whether `id` is selected.
    pub fn contains(&self, id: &ElementId) -> bool {
        self.0.contains(id)
    }

    /// How many elements are selected.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether nothing is selected.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl FromIterator<ElementId> for Selection {
    fn from_iter<I: IntoIterator<Item = ElementId>>(iter: I) -> Self {
        Self(iter.into_iter().collect())
    }
}

/// A board being edited: the board, its scene kept in step, the selection, and the undo
/// history of per-element snapshots.
#[derive(Debug)]
pub struct Document {
    board: Board,
    scene: Scene,
    selection: Selection,
    access: Access,
    history: History,
    state: StateId,
    saved: StateId,
    /// The next fresh state id; ids count up from here and are never reused.
    next: u64,
}

impl Document {
    /// A document over a loaded board and the scene built from it, with nothing selected.
    pub fn new(loaded: Loaded, scene: Scene) -> Self {
        Self {
            board: loaded.board,
            scene,
            selection: Selection::default(),
            access: loaded.access,
            history: History::new(HISTORY_ENTRIES, HISTORY_BYTES),
            state: StateId::LOADED,
            saved: StateId::LOADED,
            next: 1,
        }
    }

    /// The board as edited so far.
    pub fn board(&self) -> &Board {
        &self.board
    }

    /// The scene, current with the board.
    pub fn scene(&self) -> &Scene {
        &self.scene
    }

    /// Whether the board's format is newer than this build writes, so every edit is refused.
    pub fn is_read_only(&self) -> bool {
        matches!(self.access, Access::ReadOnly { .. })
    }

    /// The selected elements.
    pub fn selection(&self) -> &Selection {
        &self.selection
    }

    /// Replaces the selection, dropping ids not on the board. Selecting is not an undo step,
    /// so it keeps the redo stack.
    pub fn select(&mut self, s: Selection) {
        self.selection =
            s.0.into_iter()
                .filter(|id| self.board.get(id).is_some())
                .collect();
    }

    /// Applies `e` as one undo step and returns whether any element changed; an edit that
    /// changes nothing records nothing. A refused edit leaves the board untouched, and a
    /// read-only board refuses every edit.
    pub fn apply(&mut self, e: Edit, m: &dyn TextMeasure) -> Result<bool, EditError> {
        if self.is_read_only() {
            return Err(EditError::ReadOnly);
        }
        // An insert selects what it added; other edits keep whatever of the selection survives.
        let mut selected = None;
        let changes = match e {
            Edit::Translate { ids, dx, dy } => self.translated(&ids, dx, dy, m)?,
            Edit::Delete { ids } => self.deleted(&ids, m),
            Edit::Insert { elements } => {
                let changes = self.inserted(elements)?;
                selected = Some(Selection(changes.keys().cloned().collect()));
                changes
            }
            Edit::Resize { id, geometry } => self.resized(&id, &geometry)?,
            Edit::Style { ids, patch } => self.styled(&ids, &patch),
            Edit::SetText { id, text } => self.texted(&id, &text, m)?,
        };
        if changes.is_empty() {
            return Ok(false);
        }
        put(&mut self.board, &changes, Side::After)?;
        self.scene
            .invalidate_many(&self.board, m, &changes.keys().cloned().collect());
        // Whatever the edit removed leaves the selection; undo brings the old selection back.
        let before = self.selection.clone();
        match selected {
            Some(s) => self.selection = s,
            None => self.selection.0.retain(|id| self.board.get(id).is_some()),
        }
        let state = StateId(self.next);
        self.next += 1;
        let after = self.selection.clone();
        let bytes = entry_bytes(&changes, &before, &after);
        self.history.push(Entry {
            changes,
            before,
            after,
            prior: self.state,
            state,
            bytes,
        });
        self.state = state;
        Ok(true)
    }

    /// Takes back the newest undoable edit; false when there is none.
    pub fn undo(&mut self, m: &dyn TextMeasure) -> bool {
        let Some(entry) = self.history.undo() else {
            return false;
        };
        if put(&mut self.board, &entry.changes, Side::Before).is_err() {
            self.history.redo();
            return false;
        }
        self.scene
            .invalidate_many(&self.board, m, &entry.changes.keys().cloned().collect());
        self.selection = entry.before.clone();
        self.state = entry.prior;
        true
    }

    /// Reapplies the oldest undone edit; false when there is none.
    pub fn redo(&mut self, m: &dyn TextMeasure) -> bool {
        let Some(entry) = self.history.redo() else {
            return false;
        };
        if put(&mut self.board, &entry.changes, Side::After).is_err() {
            self.history.undo();
            return false;
        }
        self.scene
            .invalidate_many(&self.board, m, &entry.changes.keys().cloned().collect());
        self.selection = entry.after.clone();
        self.state = entry.state;
        true
    }

    /// The board's current state.
    pub fn state(&self) -> StateId {
        self.state
    }

    /// Records the current state as the one on disk.
    pub fn mark_saved(&mut self) {
        self.saved = self.state;
    }

    /// Records that the file on disk no longer matches any state in the history, so the board
    /// stays dirty, through undo and redo, until the next [`Self::mark_saved`].
    pub fn mark_diverged(&mut self) {
        // A fresh id is never reused, so no state the history can reach equals it.
        self.saved = StateId(self.next);
        self.next += 1;
    }

    /// Whether the board differs from the state last marked saved (at first, the loaded one).
    pub fn is_dirty(&self) -> bool {
        self.state != self.saved
    }

    /// How many edits can be undone.
    pub fn history_len(&self) -> usize {
        self.history.len()
    }

    /// The estimated memory the undo history holds, in bytes.
    pub fn history_bytes(&self) -> usize {
        self.history.bytes()
    }

    /// Every element `ids` would move, before and after, range-checked before anything is
    /// written. Elements the move leaves equal, such as arrows bound at both ends to moved
    /// targets, are left out.
    fn translated(
        &self,
        ids: &[ElementId],
        dx: i32,
        dy: i32,
        m: &dyn TextMeasure,
    ) -> Result<BTreeMap<ElementId, Change>, EditError> {
        let listed: BTreeSet<&ElementId> = ids.iter().collect();
        let mut changes = BTreeMap::new();
        for id in ids {
            let Some(e) = self.board.get(id) else {
                continue;
            };
            let mut moved = shifted(e, i64::from(dx), i64::from(dy))
                .ok_or_else(|| EditError::OutOfRange { id: id.clone() })?;
            // An end whose target stays behind is freed at its painted tip plus the offset,
            // resolved on the board before the move, so the arrow keeps its look.
            let behind = |end: &ArrowEnd| match end {
                ArrowEnd::Bound { target, .. } => !listed.contains(target),
                ArrowEnd::Free(_) => false,
            };
            if let (Kind::Arrow(a), Kind::Arrow(f)) = (&e.kind, &mut moved.kind)
                && (behind(&a.from) || behind(&a.to))
            {
                let (from, to) = tips(a, e.stroke.width, &self.board, m);
                for (end, (x, y)) in [(&mut f.from, from), (&mut f.to, to)] {
                    if behind(end) {
                        *end = ArrowEnd::Free(snapped((x + f64::from(dx), y + f64::from(dy))));
                    }
                }
            }
            // A freed end no longer has the target its qualifiers described.
            if let Kind::Arrow(a) = &e.kind {
                for (end, side) in [(&a.from, End::From), (&a.to, End::To)] {
                    if behind(end) {
                        moved.clear_end_entries(side);
                    }
                }
            }
            if moved != *e {
                let change = Change {
                    before: Some(e.clone()),
                    after: Some(moved),
                };
                changes.insert(id.clone(), change);
            }
        }
        Ok(changes)
    }

    /// The element `id` with `g` written into it, or nothing when the id is missing, `g` does
    /// not fit, or the element would stay as it is. A binding is checked against the board;
    /// range checks happen when the change is put.
    fn resized(
        &self,
        id: &ElementId,
        g: &Geometry,
    ) -> Result<BTreeMap<ElementId, Change>, EditError> {
        let mut changes = BTreeMap::new();
        if let Some(e) = self.board.get(id)
            && let Some(after) = handle::reshaped(e, g)
            && after != *e
        {
            // Only the end being bound is checked, so a loaded bad binding on the other end
            // does not block it.
            if let (Geometry::Bind { end, target, .. }, Kind::Arrow(a)) = (g, &e.kind) {
                let other = match end {
                    LineEnd::Start => &a.to,
                    LineEnd::End => &a.from,
                };
                if !bind::end_bindable(id, target, other, |t| self.board.get(t)) {
                    return Err(EditError::Unbindable);
                }
            }
            // Normalising a stored negative side flips the frame anchors live in, so the
            // arrows bound here mirror on that axis to stay where they were drawn.
            let axes = anchor::flips(&e.kind, &after.kind);
            if axes != (false, false) {
                for arrow in self.scene.bound_to(id).filter_map(|a| self.board.get(a)) {
                    let change = Change {
                        before: Some(arrow.clone()),
                        after: Some(anchor::flipped(arrow, id, axes)),
                    };
                    changes.insert(arrow.id.clone(), change);
                }
            }
            let change = Change {
                before: Some(e.clone()),
                after: Some(after),
            };
            changes.insert(id.clone(), change);
        }
        Ok(changes)
    }

    /// Every element `ids` names that `patch` alters, before and after. Ranges are checked
    /// when the changes are put, which refuses the whole restyle.
    fn styled(&self, ids: &[ElementId], patch: &StylePatch) -> BTreeMap<ElementId, Change> {
        let mut changes = BTreeMap::new();
        for id in ids {
            let Some(e) = self.board.get(id) else {
                continue;
            };
            let after = style::restyled(e, patch);
            if after != *e {
                let change = Change {
                    before: Some(e.clone()),
                    after: Some(after),
                };
                changes.insert(id.clone(), change);
            }
        }
        changes
    }

    /// Each new element as a change from nothing. Ids are checked here because the board's own
    /// insert silently replaces an element with the same id, and bound arrow ends may target
    /// the board or the insert's own elements.
    fn inserted(&self, elements: Vec<Element>) -> Result<BTreeMap<ElementId, Change>, EditError> {
        let mut changes = BTreeMap::new();
        for e in elements {
            if self.board.contains_id(e.id.as_str()) || changes.contains_key(&e.id) {
                return Err(EditError::Exists { id: e.id });
            }
            let id = e.id.clone();
            let change = Change {
                before: None,
                after: Some(e),
            };
            changes.insert(id, change);
        }
        let find = |t: &ElementId| {
            self.board
                .get(t)
                .or_else(|| changes.get(t).and_then(|c| c.after.as_ref()))
        };
        if !changes
            .values()
            .filter_map(|c| c.after.as_ref())
            .all(|e| bind::bindable(e, find))
        {
            return Err(EditError::Unbindable);
        }
        Ok(changes)
    }

    /// Every element `ids` would remove, with its snapshot, plus each surviving arrow bound
    /// to one of them with that end set free where the scene drew it.
    fn deleted(&self, ids: &[ElementId], m: &dyn TextMeasure) -> BTreeMap<ElementId, Change> {
        let mut changes: BTreeMap<ElementId, Change> = ids
            .iter()
            .filter_map(|id| self.board.get(id))
            .map(|e| {
                let change = Change {
                    before: Some(e.clone()),
                    after: None,
                };
                (e.id.clone(), change)
            })
            .collect();
        // Ends resolve against the board before anything goes, so they land where they were.
        let doomed: BTreeSet<ElementId> = changes.keys().cloned().collect();
        let gone = |end: &ArrowEnd| match end {
            ArrowEnd::Bound { target, .. } => doomed.contains(target),
            ArrowEnd::Free(_) => false,
        };
        for e in self.board.elements() {
            if doomed.contains(&e.id) {
                continue;
            }
            let Kind::Arrow(a) = &e.kind else {
                continue;
            };
            if !gone(&a.from) && !gone(&a.to) {
                continue;
            }
            // Freed at the painted tips, so the arrow looks the same once its target is gone.
            let (from, to) = tips(a, e.stroke.width, &self.board, m);
            let mut freed = e.clone();
            if let Kind::Arrow(f) = &mut freed.kind {
                for (end, tip) in [(&mut f.from, from), (&mut f.to, to)] {
                    if gone(end) {
                        *end = ArrowEnd::Free(snapped(tip));
                    }
                }
            }
            for (end, side) in [(&a.from, End::From), (&a.to, End::To)] {
                if gone(end) {
                    freed.clear_end_entries(side);
                }
            }
            let change = Change {
                before: Some(e.clone()),
                after: Some(freed),
            };
            changes.insert(e.id.clone(), change);
        }
        changes
    }
}

/// An entry's estimated size: once per change, its map slot (key and both snapshot slots, empty
/// or not) and the key's text, plus the heap of every present snapshot; then 64 B and the id's
/// length for each id in either selection.
fn entry_bytes(
    changes: &BTreeMap<ElementId, Change>,
    before: &Selection,
    after: &Selection,
) -> usize {
    // A snapshot's inline size already sits in the map slot, so only its remainder is added.
    let snapshots = changes
        .iter()
        .map(|(id, c)| {
            let heap = c
                .before
                .iter()
                .chain(&c.after)
                .map(|e| e.approx_bytes().saturating_sub(size_of::<Element>()))
                .fold(0usize, usize::saturating_add);
            size_of::<(ElementId, Change)>()
                .saturating_add(id.as_str().len())
                .saturating_add(heap)
        })
        .fold(0usize, usize::saturating_add);
    let ids = before
        .0
        .iter()
        .chain(&after.0)
        .map(|id| 64 + id.as_str().len())
        .sum::<usize>();
    snapshots.saturating_add(ids)
}

/// Which snapshot of a change to write.
#[derive(Clone, Copy)]
enum Side {
    Before,
    After,
}

impl Side {
    fn of(self, c: &Change) -> Option<&Element> {
        match self {
            Side::Before => c.before.as_ref(),
            Side::After => c.after.as_ref(),
        }
    }

    fn other(self) -> Side {
        match self {
            Side::Before => Side::After,
            Side::After => Side::Before,
        }
    }
}

/// Writes one side of `changes` to the board, removals first so no insert is checked against
/// an element on its way out. If an insert is refused, the other side is written back.
fn put(
    board: &mut Board,
    changes: &BTreeMap<ElementId, Change>,
    side: Side,
) -> Result<(), LimitReached> {
    for (id, c) in changes {
        if side.of(c).is_none() {
            board.remove(id);
        }
    }
    for c in changes.values() {
        if let Some(e) = side.of(c)
            && let Err(err) = board.insert(e.clone())
        {
            restore(board, changes, side.other());
            return Err(err);
        }
    }
    Ok(())
}

/// Puts back one side of `changes` after a refused write. That side was on the board before,
/// within every limit, so its inserts fit and their results carry nothing.
fn restore(board: &mut Board, changes: &BTreeMap<ElementId, Change>, side: Side) {
    for (id, c) in changes {
        if side.of(c).is_none() {
            board.remove(id);
        }
    }
    for c in changes.values() {
        if let Some(e) = side.of(c) {
            let _ = board.insert(e.clone());
        }
    }
}

/// A world point rounded to board units and clamped into the coordinate range.
fn snapped((x, y): (f64, f64)) -> Point {
    let max = f64::from(COORD_MAX);
    let unit = |v: f64| v.round().clamp(-max, max) as i32;
    Point::new(unit(x), unit(y))
}

/// A copy of `e` moved by `(dx, dy)`, or `None` when a moved position leaves the coordinate
/// range. Bound arrow ends stay as they are; the caller frees those left behind.
fn shifted(e: &Element, dx: i64, dy: i64) -> Option<Element> {
    let shift = |p: &mut Point| -> Option<()> {
        let max = i64::from(COORD_MAX);
        let (x, y) = (i64::from(p.x) + dx, i64::from(p.y) + dy);
        if !(-max..=max).contains(&x) || !(-max..=max).contains(&y) {
            return None;
        }
        *p = Point::new(i32::try_from(x).ok()?, i32::try_from(y).ok()?);
        Some(())
    };
    let mut copy = e.clone();
    match &mut copy.kind {
        Kind::Rect(b) | Kind::Ellipse(b) | Kind::Diamond(b) => shift(&mut b.at)?,
        Kind::Line(p) | Kind::Freedraw(p) => shift(&mut p.at)?,
        Kind::Text(t) => shift(&mut t.at)?,
        Kind::Arrow(a) => {
            for end in [&mut a.from, &mut a.to] {
                match end {
                    ArrowEnd::Free(p) => shift(p)?,
                    ArrowEnd::Bound { .. } => {}
                }
            }
        }
    }
    Some(copy)
}

#[cfg(test)]
mod tests {
    //! The rollback paths a public board cannot reach: a write the board refuses part way.

    use super::history::{Change, Entry};
    use super::{Document, Side, StateId, put};
    use crate::board::{
        Board, Boxed, COORD_MAX, Element, ElementId, Kind, Point, Seed, Size, ZKey, load, write,
    };
    use crate::scene::{FixedAdvance, Scene};
    use std::collections::BTreeMap;

    const STUB: FixedAdvance = FixedAdvance::new(0.5, 1.25);

    fn rect(i: &str, x: i32) -> Element {
        let body = Boxed::new(Point::new(x, 0), Size::new(200, 100));
        let id = ElementId::new(i).unwrap();
        Element::new(
            id,
            Seed::new(1).unwrap(),
            ZKey::new("a1").unwrap(),
            Kind::Rect(body),
        )
    }

    /// A rect past the coordinate range, which the board refuses to insert.
    fn refused(i: &str) -> Element {
        rect(i, COORD_MAX + 1)
    }

    fn change(before: Option<Element>, after: Option<Element>) -> Change {
        Change { before, after }
    }

    fn board() -> Board {
        let mut b = Board::new();
        b.insert(rect("a", 0)).unwrap();
        b.insert(rect("b", 400)).unwrap();
        b
    }

    fn entry(changes: BTreeMap<ElementId, Change>) -> Entry {
        Entry {
            changes,
            before: Default::default(),
            after: Default::default(),
            prior: StateId::LOADED,
            state: StateId(1),
            bytes: 0,
        }
    }

    #[test]
    fn a_refused_insert_writes_the_other_side_back() {
        let mut b = board();
        let original = write(&b).unwrap();
        // "a" is removed before "b"'s refused insert runs, so only the rollback brings it back.
        let changes = BTreeMap::from([
            (
                ElementId::new("a").unwrap(),
                change(Some(rect("a", 0)), None),
            ),
            (
                ElementId::new("b").unwrap(),
                change(Some(rect("b", 400)), Some(refused("b"))),
            ),
        ]);
        assert!(put(&mut b, &changes, Side::After).is_err());
        assert_eq!(write(&b).unwrap(), original);
    }

    fn document() -> Document {
        let loaded = load(write(&board()).unwrap().as_bytes()).unwrap();
        let scene = Scene::build(&loaded.board, &STUB);
        Document::new(loaded, scene)
    }

    #[test]
    fn a_refused_undo_keeps_the_entry_undoable() {
        let mut d = document();
        let original = write(d.board()).unwrap();
        let a = ElementId::new("a").unwrap();
        d.history.push(entry(BTreeMap::from([(
            a,
            change(Some(refused("a")), Some(rect("a", 0))),
        )])));
        assert!(!d.undo(&STUB));
        assert_eq!(d.history_len(), 1);
        assert_eq!(write(d.board()).unwrap(), original);
    }

    #[test]
    fn a_refused_redo_keeps_the_entry_redoable() {
        let mut d = document();
        let original = write(d.board()).unwrap();
        let a = ElementId::new("a").unwrap();
        d.history.push(entry(BTreeMap::from([(
            a,
            change(Some(rect("a", 0)), Some(refused("a"))),
        )])));
        assert!(d.history.undo().is_some());
        assert!(!d.redo(&STUB));
        assert_eq!(d.history_len(), 0);
        assert_eq!(write(d.board()).unwrap(), original);
    }
}
