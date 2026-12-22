//! What each edit changes, worked out from the board alone: the before and after of every
//! element an edit touches, checked before anything is written.

use std::collections::{BTreeMap, BTreeSet};

use super::history::Change;
use super::{EditError, Geometry, LineEnd, StylePatch, bind, handle, shifted, snapped, style};
use crate::board::{ArrowEnd, Board, Element, ElementId, End, Kind};
use crate::scene::{TextMeasure, anchor, tips};

/// Every element `ids` would move, before and after, range-checked before anything is
/// written. Elements the move leaves equal, such as arrows bound at both ends to moved
/// targets, are left out.
pub(super) fn translated(
    board: &Board,
    ids: &[ElementId],
    dx: i32,
    dy: i32,
    m: &dyn TextMeasure,
) -> Result<BTreeMap<ElementId, Change>, EditError> {
    let listed: BTreeSet<&ElementId> = ids.iter().collect();
    let mut changes = BTreeMap::new();
    for id in ids {
        let Some(e) = board.get(id) else {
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
            let (from, to) = tips(a, e.stroke.width, board, m);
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
pub(super) fn resized(
    board: &Board,
    id: &ElementId,
    g: &Geometry,
) -> Result<BTreeMap<ElementId, Change>, EditError> {
    let mut changes = BTreeMap::new();
    if let Some(e) = board.get(id)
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
            if !bind::end_bindable(id, target, other, |t| board.get(t)) {
                return Err(EditError::Unbindable);
            }
        }
        // Normalising a stored negative side flips the frame anchors live in, so the
        // arrows bound here mirror on that axis to stay where they were drawn.
        let axes = anchor::flips(&e.kind, &after.kind);
        if axes != (false, false) {
            for arrow in bound_to(board, id) {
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
pub(super) fn styled(
    board: &Board,
    ids: &[ElementId],
    patch: &StylePatch,
) -> BTreeMap<ElementId, Change> {
    let mut changes = BTreeMap::new();
    for id in ids {
        let Some(e) = board.get(id) else {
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
pub(super) fn inserted(
    board: &Board,
    elements: Vec<Element>,
) -> Result<BTreeMap<ElementId, Change>, EditError> {
    let mut changes = BTreeMap::new();
    for e in elements {
        if board.contains_id(e.id.as_str()) || changes.contains_key(&e.id) {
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
        board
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
/// to one of them with that end set free at the tip the board resolves it to.
pub(super) fn deleted(
    board: &Board,
    ids: &[ElementId],
    m: &dyn TextMeasure,
) -> BTreeMap<ElementId, Change> {
    let mut changes: BTreeMap<ElementId, Change> = ids
        .iter()
        .filter_map(|id| board.get(id))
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
    for e in board.elements() {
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
        let (from, to) = tips(a, e.stroke.width, board, m);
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

/// Every arrow on the board with either end bound to `id`.
fn bound_to<'a>(board: &'a Board, id: &'a ElementId) -> impl Iterator<Item = &'a Element> {
    let here = move |end: &ArrowEnd| matches!(end, ArrowEnd::Bound { target, .. } if target == id);
    board.elements().filter(move |e| {
        let Kind::Arrow(a) = &e.kind else {
            return false;
        };
        here(&a.from) || here(&a.to)
    })
}
