//! Building a new element without a pointer gesture, the way the tools build theirs: one step
//! gives it its id, seed and paint key, and a box without a size is fitted to its label.

use std::f64::consts::SQRT_2;

use super::bind::bindable;
use super::{DEFAULT_BOX_SIDE, NewStyle};
use crate::board::{
    Arrow, ArrowEnd, Board, Boxed, COORD_MAX, Element, Kind, LABEL_FONT, Limit, LimitReached, Path,
    Point, Rng, Size, Stroke, Text, check_element, check_text,
};
use crate::scene::{TextMeasure, label_size};
use crate::text::normalise_newlines;

/// World units kept clear on each side of a fitted box's label: half the label font size.
pub const LABEL_FIT_PAD: i32 = LABEL_FONT.size as i32 / 20;

/// The outline of a box element.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoxShape {
    /// A rectangle.
    Rect,
    /// An ellipse.
    Ellipse,
    /// A diamond.
    Diamond,
}

/// The size of a `shape` box that holds `label`. A blank label gives the default square.
pub fn fit_label(shape: BoxShape, label: &str, m: &dyn TextMeasure) -> Size {
    let label = normalise_newlines(label);
    if label.trim().is_empty() {
        return Size::new(DEFAULT_BOX_SIDE, DEFAULT_BOX_SIDE);
    }
    // Excalidraw's container rule for bound text: the padded block as it is in a rectangle,
    // times sqrt(2) in an ellipse and 2 in a diamond, which keeps its corners inside both.
    let factor = match shape {
        BoxShape::Rect => 1.0,
        BoxShape::Ellipse => SQRT_2,
        BoxShape::Diamond => 2.0,
    };
    // Both steps are clamped into the coordinate range before the cast, so a wild measurement
    // cannot wrap.
    let top = f64::from(COORD_MAX);
    let side = |block: f32, least: i32| {
        let padded = f64::from(block).ceil().clamp(0.0, top) + f64::from(2 * LABEL_FIT_PAD);
        ((padded * factor).ceil().clamp(1.0, top) as i32).max(least)
    };
    let (w, h) = label_size(&label, m);
    Size::new(side(w, DEFAULT_BOX_SIDE), side(h, 1))
}

/// A new element of `kind` in `stroke`: the paint key is checked before `rng` moves, then the
/// id is drawn, then the seed.
pub(super) fn mint(
    board: &Board,
    rng: &mut Rng,
    kind: Kind,
    stroke: Stroke,
) -> Result<Element, LimitReached> {
    let z = board.next_z()?;
    let (id, seed) = (rng.element_id(board), rng.seed());
    let mut element = Element::new(id, seed, z, kind);
    element.stroke = stroke;
    Ok(element)
}

/// A new element to build.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NewElement {
    /// A box with its top-left corner at `at`. Without a size it fits its label, or is the
    /// default square when it has none.
    Box {
        /// The outline.
        shape: BoxShape,
        /// The top-left corner.
        at: Point,
        /// The extent, each side at least 1; `None` to fit the label.
        size: Option<Size>,
        /// The text inside; a blank one is no label.
        label: Option<String>,
    },
    /// A free text in the default font with its top-left corner at `at`.
    Text {
        /// The top-left corner.
        at: Point,
        /// The text; it may not be blank.
        content: String,
    },
    /// A straight line between two board points.
    Line {
        /// The start.
        from: Point,
        /// The finish.
        to: Point,
    },
    /// An arrow between two ends, bound or free.
    Arrow {
        /// The start end.
        from: ArrowEnd,
        /// The finish end.
        to: ArrowEnd,
        /// The text along the arrow; a blank one is no label.
        label: Option<String>,
    },
}

/// Why a new element was not built.
#[non_exhaustive]
#[derive(Debug, thiserror::Error)]
pub enum NewElementError {
    /// A text's content is blank.
    #[error("a text needs content")]
    Blank,
    /// A box side under 1, or a line or free arrow whose ends meet.
    #[error("the element has no extent")]
    Empty,
    /// A value outside its format, a text past its caps, or no paint key left.
    #[error(transparent)]
    Limit(#[from] LimitReached),
    /// An arrow end's target is missing, cannot be bound to, or is the other end's target.
    #[error("an arrow cannot bind to that element")]
    Unbindable,
}

/// Builds the element `spec` describes for `board`, ready for `Edit::Insert`: a fresh id and
/// seed from `rng`, the paint key above the board's top element, `style`'s stroke, and its
/// fill (boxes) or heads (arrows). Nothing is inserted, so apply each element before building
/// the next: two builds against the same board get the same paint key. A refusal here leaves
/// `rng` untouched, but board totals are not checked here: on a full board this returns `Ok`
/// and moves `rng`, and the insert is what refuses with the element limit. Labels and content
/// are stored as given apart from their line breaks: nothing is trimmed and no hidden or
/// control character is filtered, so text from outside must be checked with [`crate::text`]
/// first.
pub fn new_element(
    board: &Board,
    rng: &mut Rng,
    spec: NewElement,
    style: &NewStyle,
    m: &dyn TextMeasure,
) -> Result<Element, NewElementError> {
    let kind = body(spec, style, m)?;
    // Minted on a copy of the rng, adopted only once nothing can refuse the element, so a
    // retry after a refusal draws the ids the tools would.
    let mut draw = rng.clone();
    let element = mint(board, &mut draw, kind, style.stroke)?;
    check_element(&element)?;
    if !bindable(&element, |target| board.get(target)) {
        return Err(NewElementError::Unbindable);
    }
    *rng = draw;
    Ok(element)
}

/// The body `spec` describes in `style`, with what one body can get wrong alone refused: no
/// extent, a blank text, a text past its caps. Coordinate ranges are left to the element check.
fn body(spec: NewElement, style: &NewStyle, m: &dyn TextMeasure) -> Result<Kind, NewElementError> {
    match spec {
        NewElement::Box {
            shape,
            at,
            size,
            label,
        } => {
            let label = stored_label(label)?;
            let size = match (size, &label) {
                (Some(size), _) if size.w < 1 || size.h < 1 => return Err(NewElementError::Empty),
                (Some(size), _) => size,
                (None, Some(text)) => fit_label(shape, text, m),
                (None, None) => Size::new(DEFAULT_BOX_SIDE, DEFAULT_BOX_SIDE),
            };
            let mut boxed = Boxed::new(at, size);
            boxed.fill = style.fill;
            boxed.label = label;
            Ok(match shape {
                BoxShape::Rect => Kind::Rect(boxed),
                BoxShape::Ellipse => Kind::Ellipse(boxed),
                BoxShape::Diamond => Kind::Diamond(boxed),
            })
        }
        NewElement::Text { at, content } => {
            let content = normalise_newlines(&content).into_owned();
            if content.trim().is_empty() {
                return Err(NewElementError::Blank);
            }
            check_text(&content)?;
            Ok(Kind::Text(Text::new(at, content)))
        }
        NewElement::Line { from, to } => {
            if from == to {
                return Err(NewElementError::Empty);
            }
            // A path point is in tenths from the path's start; the span is worked wide so
            // ends at opposite edges of `i32` refuse instead of overflowing.
            let tenths = |a: i32, b: i32| {
                i32::try_from((i64::from(b) - i64::from(a)) * 10)
                    .map_err(|_| LimitReached::new(Limit::Range))
            };
            let end = Point::new(tenths(from.x, to.x)?, tenths(from.y, to.y)?);
            Ok(Kind::Line(Path::new(from, vec![Point::new(0, 0), end])))
        }
        NewElement::Arrow { from, to, label } => {
            if matches!((&from, &to), (ArrowEnd::Free(a), ArrowEnd::Free(b)) if a == b) {
                return Err(NewElementError::Empty);
            }
            let mut arrow = Arrow::new(from, to);
            arrow.heads = style.heads;
            arrow.label = stored_label(label)?;
            Ok(Kind::Arrow(arrow))
        }
    }
}

/// A label as the board stores it: line breaks normalised, a blank one dropped, and one past
/// the text caps refused.
fn stored_label(label: Option<String>) -> Result<Option<String>, LimitReached> {
    let Some(label) = label else {
        return Ok(None);
    };
    let label = normalise_newlines(&label).into_owned();
    if label.trim().is_empty() {
        return Ok(None);
    }
    check_text(&label)?;
    Ok(Some(label))
}
