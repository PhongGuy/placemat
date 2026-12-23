//! Copying a selection as board text, parsing it back with fresh ids, and duplicating.

use std::collections::{BTreeMap, BTreeSet};

use crate::board::{
    Access, ArrowEnd, Board, Element, ElementId, End, Kind, Limit, LimitReached, LoadError, Rng,
    WriteError, ZKey, load, write,
};
use crate::scene::{Rect, Scene, TextMeasure, tips};

use super::{Document, Edit, EditError, Selection, bind, shifted, snapped};

/// Elements parsed from clipboard text, with ids and z keys drawn against one board state;
/// apply at once, never keep across edits.
#[non_exhaustive]
#[derive(Debug, Clone)]
pub struct Clip {
    /// The remapped elements in source paint order.
    elements: Vec<Element>,
}

impl Clip {
    /// One insert of every element, in source paint order, moved by `(dx, dy)`.
    ///
    /// # Errors
    ///
    /// [`EditError::OutOfRange`] when an element would leave the coordinate range.
    pub fn into_insert(self, dx: i32, dy: i32) -> Result<Edit, EditError> {
        let elements = self
            .elements
            .iter()
            .map(|e| {
                shifted(e, i64::from(dx), i64::from(dy))
                    .ok_or_else(|| EditError::OutOfRange { id: e.id.clone() })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Edit::Insert { elements })
    }

    /// The union of the elements' painted bounds, as the scene builds them, before any offset.
    pub fn bounds(&self, m: &dyn TextMeasure) -> Rect {
        self.scene(m)
            .bounds()
            .unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0))
    }

    /// The elements alone, built to be measured: without fill lines, which can take seconds to
    /// draw and leave the bounds as they are.
    fn scene(&self, m: &dyn TextMeasure) -> Scene {
        // Each element fitted the board it was parsed from, so a refused insert is only skipped.
        let mut board = Board::new();
        for e in &self.elements {
            let _ = board.insert(e.clone());
        }
        Scene::outline(&board, m)
    }
}

/// Why clipboard text could not be pasted or a selection duplicated. A refusal changes nothing.
#[non_exhaustive]
#[derive(Debug, thiserror::Error)]
pub enum PasteError {
    /// The text is not a board this build reads.
    #[error("the clipboard does not hold Placemat shapes: {0}")]
    NotABoard(LoadError),
    /// The text was written by a newer Placemat.
    #[error("the shapes were copied from a newer Placemat (board version {found})")]
    Newer {
        /// The version the text declares.
        found: u32,
    },
    /// The text is a board with no element.
    #[error("the copied board holds no shapes")]
    Empty,
    /// A paint key could not be drawn above the board.
    #[error(transparent)]
    Limit(LimitReached),
    /// The selection could not be written as board text.
    #[error(transparent)]
    Write(WriteError),
    /// The insert could not be built.
    #[error(transparent)]
    Edit(EditError),
}

/// The selected elements of `doc` as canonical `.board` text, or `None` when no id in `ids`
/// is on the board. Board-level unknown data stays behind; each element keeps its own. An
/// arrow end bound outside the selection is freed at its painted tip, without its qualifiers.
///
/// # Errors
///
/// [`WriteError::ReadOnly`] for a board read at a newer version, and any error of
/// [`write`](fn@write) for the copied board.
pub fn copy(
    doc: &Document,
    ids: &Selection,
    m: &dyn TextMeasure,
) -> Result<Option<String>, WriteError> {
    // Writing the fresh board would succeed, so a newer board must be refused here.
    if doc.is_read_only() {
        return Err(WriteError::ReadOnly {
            found: doc.board().version(),
        });
    }
    let source = doc.board();
    let mut out = Board::new();
    for id in ids.iter() {
        let Some(e) = source.get(id) else {
            continue;
        };
        let mut copied = e.clone();
        // An end whose target the copy does not write is freed where it was painted on the
        // source board; a selected id that is no element, such as an unknown node, stays behind.
        let behind = |end: &ArrowEnd| match end {
            ArrowEnd::Bound { target, .. } => !ids.contains(target) || source.get(target).is_none(),
            ArrowEnd::Free(_) => false,
        };
        if let Kind::Arrow(a) = &e.kind
            && (behind(&a.from) || behind(&a.to))
        {
            let (from, to) = tips(a, e.stroke.width, source, m);
            if let Kind::Arrow(c) = &mut copied.kind {
                for (end, tip) in [(&mut c.from, from), (&mut c.to, to)] {
                    if behind(end) {
                        *end = ArrowEnd::Free(snapped(tip));
                    }
                }
            }
            for (end, side) in [(&a.from, End::From), (&a.to, End::To)] {
                if behind(end) {
                    copied.clear_end_entries(side);
                }
            }
        }
        // The source board met every limit, so a subset of it cannot pass one.
        out.insert(copied).map_err(|r| WriteError::OverLimit {
            limit: r.limit.as_str(),
        })?;
    }
    if out.is_empty() {
        return Ok(None);
    }
    write(&out).map(Some)
}

/// Parses untrusted clipboard `text` as board elements to paste onto `board`, with fresh ids
/// from `rng` and z keys above the board's top, kept in the text's paint order. Seeds and each
/// element's unknown data are kept; a bound end's target is renamed with the elements, and an
/// end the insert would refuse is freed at its painted tip.
///
/// # Errors
///
/// [`PasteError::NotABoard`] when the text does not load, [`PasteError::Newer`] for a newer
/// version, [`PasteError::Empty`] for a board with no element, and [`PasteError::Limit`] when
/// no z key fits above the board.
pub fn parse(
    text: &str,
    board: &Board,
    rng: &mut Rng,
    m: &dyn TextMeasure,
) -> Result<Clip, PasteError> {
    // A newer board that fails to load still names its version rather than its error.
    let loaded = load(text.as_bytes()).map_err(|e| {
        if let LoadError::Newer { found } = e {
            PasteError::Newer { found }
        } else {
            PasteError::NotABoard(e)
        }
    })?;
    if let Access::ReadOnly { found } = loaded.access {
        return Err(PasteError::Newer { found });
    }
    let source = loaded.board;
    let order: Vec<&Element> = source.paint_order().collect();
    if order.is_empty() {
        return Err(PasteError::Empty);
    }
    // Every z key is drawn before any id, so a board with no room on top refuses the paste
    // without advancing the rng.
    let mut keys: Vec<ZKey> = Vec::with_capacity(order.len());
    for _ in &order {
        let next = match keys.last() {
            None => board.next_z(),
            Some(z) => z.after().ok_or(LimitReached::new(Limit::Order)),
        }
        .map_err(PasteError::Limit)?;
        keys.push(next);
    }
    let mut drawn = BTreeSet::new();
    let mut ids = BTreeMap::new();
    for e in &order {
        let fresh = rng.element_id_avoiding(board, &drawn);
        drawn.insert(fresh.clone());
        ids.insert(e.id.clone(), fresh);
    }
    // Free every bound end the insert would refuse, judged on the text as loaded; then rename
    // each element and the targets its kept ends follow through the id map.
    let elements = order
        .into_iter()
        .zip(keys)
        .map(|(e, z)| {
            let mut out = unbindable_freed(e, &source, m);
            if let Some(fresh) = ids.get(&e.id) {
                out.id = fresh.clone();
            }
            out.z = z;
            if let Kind::Arrow(a) = &mut out.kind {
                for end in [&mut a.from, &mut a.to] {
                    if let ArrowEnd::Bound { target, .. } = end
                        && let Some(fresh) = ids.get(target)
                    {
                        *target = fresh.clone();
                    }
                }
            }
            out
        })
        .collect();
    Ok(Clip { elements })
}

/// A copy of `e` whose arrow ends that [`Document`]'s inserted path would refuse are freed at
/// their painted tips, without their qualifiers. `to` is judged first, so a `from` sharing its
/// target with a freed `to` stays bound.
fn unbindable_freed(e: &Element, source: &Board, m: &dyn TextMeasure) -> Element {
    let mut out = e.clone();
    let Kind::Arrow(a) = &e.kind else {
        return out;
    };
    let find = |t: &ElementId| source.get(t);
    let (tip_from, tip_to) = tips(a, e.stroke.width, source, m);
    let keep = |end: &ArrowEnd, other: &ArrowEnd| match end {
        ArrowEnd::Bound { target, .. } => bind::end_bindable(&e.id, target, other, find),
        ArrowEnd::Free(_) => true,
    };
    let keep_to = keep(&a.to, &a.from);
    let to = if keep_to {
        a.to.clone()
    } else {
        ArrowEnd::Free(snapped(tip_to))
    };
    let keep_from = keep(&a.from, &to);
    if let Kind::Arrow(c) = &mut out.kind {
        if !keep_from {
            c.from = ArrowEnd::Free(snapped(tip_from));
        }
        c.to = to;
    }
    for (kept, side) in [(keep_from, End::From), (keep_to, End::To)] {
        if !kept {
            out.clear_end_entries(side);
        }
    }
    out
}

/// The selection copied and parsed back against the same board, moved by `(dx, dy)`, as one
/// insert; `None` when nothing selected is on the board. Never touches the clipboard.
///
/// # Errors
///
/// [`PasteError::Write`] when the selection cannot be copied (a read-only board),
/// [`PasteError::Edit`] when a copy would leave the coordinate range, and any error of [`parse`].
pub fn duplicate(
    doc: &Document,
    ids: &Selection,
    m: &dyn TextMeasure,
    rng: &mut Rng,
    dx: i32,
    dy: i32,
) -> Result<Option<Edit>, PasteError> {
    let Some(text) = copy(doc, ids, m).map_err(PasteError::Write)? else {
        return Ok(None);
    };
    let clip = parse(&text, doc.board(), rng, m)?;
    clip.into_insert(dx, dy).map(Some).map_err(PasteError::Edit)
}

#[cfg(test)]
mod tests {
    use crate::board::{Boxed, Colour, Fill, FillStyle, Point, Seed, Size};
    use crate::scene::{FixedAdvance, SetKind};

    use super::*;

    const STUB: FixedAdvance = FixedAdvance::new(0.5, 1.25);

    type Shape = fn(Boxed) -> Kind;

    #[test]
    fn measuring_draws_no_fill_lines_and_gives_the_full_bounds() {
        let shapes: [(&str, Shape); 3] = [
            ("rect", Kind::Rect),
            ("ellipse", Kind::Ellipse),
            ("diamond", Kind::Diamond),
        ];
        for (name, shape) in shapes {
            for style in [
                FillStyle::Solid,
                FillStyle::Hachure,
                FillStyle::CrossHatch,
                FillStyle::Zigzag,
            ] {
                let mut body = Boxed::new(Point::new(30, -20), Size::new(300, 200));
                body.fill = Fill::Colour {
                    colour: Colour::rgb(0, 0, 0),
                    style,
                };
                let e = Element::new(
                    ElementId::new("a").unwrap(),
                    Seed::new(1).unwrap(),
                    ZKey::new("a1").unwrap(),
                    shape(body),
                );
                let mut board = Board::new();
                board.insert(e.clone()).unwrap();
                let clip = Clip { elements: vec![e] };
                let full = Scene::build(&board, &STUB).bounds().unwrap();
                assert_eq!(clip.bounds(&STUB), full, "{name} {style:?}");
                let all = Rect::new(-1e12, -1e12, 1e12, 1e12);
                let lines = clip
                    .scene(&STUB)
                    .visible(all)
                    .any(|v| v.geometry.rough.iter().any(|s| s.kind == SetKind::Sketch));
                assert!(!lines, "{name} {style:?}: fill lines drawn to measure");
            }
        }
    }
}
