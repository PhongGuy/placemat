//! Copying a selection as board text, parsing it back with fresh ids, and duplicating.

use crate::board::{ArrowEnd, Board, End, Kind, WriteError, write};
use crate::scene::{TextMeasure, tips};

use super::{Document, Selection, snapped};

/// The selected elements of `doc` as canonical `.board` text, or `None` when no id in `ids`
/// is on the board. Board-level unknown data stays behind; each element keeps its own. An
/// arrow end bound outside the selection is freed at its painted tip, without its qualifiers.
///
/// # Errors
///
/// [`WriteError::ReadOnly`] for a board read at a newer version, and any error of
/// [`write`] for the copied board.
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
