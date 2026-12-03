//! The pure parts of in-place text editing: where the overlay sits on the canvas, what a
//! session opens with, and what ending it does to the document.

use gpui_kit::SharedString;
use placemat_core::board::{
    Board, ElementId, FontFamily, Kind, Limit, Stroke, TEXT_LINE_CHARS_MAX, TEXT_LINES_MAX,
};
use placemat_core::edit::{Document, Edit, EditError, TextTarget};
use placemat_core::scene::{Camera, LABEL_MIN_PX, TextMeasure, label_px};

use crate::viewer::editor::refusal;

/// The kit's caret width (gpui-base input/base/blink_cursor.rs:8, not exported).
pub const CARET_PX: f32 = 1.0;

/// Which point of the text block sits on a placement's anchor.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    /// The block's top-left corner.
    TopLeft,
    /// The block's centre.
    Centre,
}

/// Where a session's text sits in the world and the type it is set in.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// The anchor point, in world units.
    pub at: (f64, f64),
    /// Which point of the text block sits on `at`.
    pub anchor: Anchor,
    /// The typeface.
    pub family: FontFamily,
    /// The font size, in world units.
    pub world_size: f32,
}

impl Placement {
    /// Text in `family` at `world_size`, with its `anchor` point on `at`.
    pub fn new(at: (f64, f64), anchor: Anchor, family: FontFamily, world_size: f32) -> Self {
        Self {
            at,
            anchor,
            family,
            world_size,
        }
    }
}

/// The overlay box and type metrics, in canvas-local logical px.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OverlayRect {
    /// Left edge.
    pub left: f32,
    /// Top edge.
    pub top: f32,
    /// Width: the widest line, the caret and one device pixel.
    pub width: f32,
    /// Height: one line height per line.
    pub height: f32,
    /// The font size the overlay sets its text in.
    pub font_px: f32,
    /// The distance between baselines.
    pub line_height: f32,
}

/// The overlay for `text` placed by `p` under `camera` on a display of `scale` device pixels
/// per logical pixel. The font is the canvas's label size, floored at LABEL_MIN_PX so text too
/// small to paint stays editable; the box fits the text exactly plus room for the caret.
pub fn overlay_rect(
    text: &str,
    p: Placement,
    camera: Camera,
    scale: f64,
    m: &dyn TextMeasure,
) -> OverlayRect {
    let font_px = label_px(p.world_size, camera.zoom).unwrap_or(LABEL_MIN_PX);
    let line_height = m.line_height(font_px, p.family);
    let text_width = text
        .split('\n')
        .map(|line| m.line_width(line, font_px, p.family))
        .fold(0.0_f32, f32::max);
    let lines = text.split('\n').count() as f32;
    let height = lines * line_height;
    let (x, y) = camera.to_screen(p.at);
    let (x, y) = (x as f32, y as f32);
    // A centred block centres its text, not the caret's slack, on the anchor.
    let (left, top) = match p.anchor {
        Anchor::TopLeft => (x, y),
        Anchor::Centre => (x - text_width / 2.0, y - height / 2.0),
    };
    OverlayRect {
        left,
        top,
        width: text_width + CARET_PX + (1.0 / scale) as f32,
        height,
        font_px,
        line_height,
    }
}

/// What the canvas leaves unpainted while a session edits it.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hidden {
    /// The whole element, a free text.
    Element(ElementId),
    /// Only the element's label.
    Label(ElementId),
}

/// What an editor session opens with.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct Start {
    /// The text the input opens holding.
    pub text: String,
    /// Where the text sits and how it is set.
    pub placement: Placement,
    /// What the canvas hides while the session is open.
    pub hidden: Option<Hidden>,
    /// The input's accessible name.
    pub name: &'static str,
    /// The outline that inks the overlay's text.
    pub stroke: Stroke,
}

/// What a session on `target` opens with; None for a missing element or one with no text.
/// Only free texts open here: at their corner, in their family, hiding the element when it is
/// already on the board.
pub fn session_start(board: &Board, target: &TextTarget, _m: &dyn TextMeasure) -> Option<Start> {
    let (element, hidden) = match target {
        TextTarget::New(draft) => (&**draft, None),
        TextTarget::Element(id) => (board.get(id)?, Some(Hidden::Element(id.clone()))),
        _ => return None,
    };
    let Kind::Text(t) = &element.kind else {
        return None;
    };
    let at = (f64::from(t.at.x), f64::from(t.at.y));
    let world_size = f32::from(t.font.size) / 10.0;
    Some(Start {
        text: t.content.clone(),
        placement: Placement::new(at, Anchor::TopLeft, t.font.family, world_size),
        hidden,
        name: "Edit text",
        stroke: element.stroke,
    })
}

/// The banner for a refused text commit: the line caps and the board's text budget get their
/// own words, another limit the shape refusal's, and any other error a plain refusal.
pub fn text_banner(err: &EditError) -> SharedString {
    match err {
        EditError::Limit(r) if r.limit == Limit::Range => format!(
            "Text can hold at most {TEXT_LINES_MAX} lines of {TEXT_LINE_CHARS_MAX} characters"
        )
        .into(),
        EditError::Limit(r) if r.limit == Limit::StringBytesTotal => {
            "This board holds as much text as it can".into()
        }
        EditError::Limit(r) => refusal(r).into(),
        EditError::ReadOnly
        | EditError::OutOfRange { .. }
        | EditError::Exists { .. }
        | EditError::Unbindable
        | _ => "Could not change the text".into(),
    }
}

/// What ending a session does.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub enum Ending {
    /// Apply this edit.
    Apply(Edit),
    /// Nothing changed, or a new text was left blank.
    Nothing,
    /// The edited element is no longer on the board.
    Gone,
    /// The text is refused; the banner says why.
    Refused(SharedString),
}

/// Gone for an Element target not on the board; else TextTarget::commit(value): Err ->
/// Refused(text_banner), Ok(None) -> Nothing, Ok(Some(edit)) -> Apply(edit).
pub fn ending(doc: &Document, target: &TextTarget, value: &str) -> Ending {
    if let TextTarget::Element(id) = target
        && doc.board().get(id).is_none()
    {
        return Ending::Gone;
    }
    match target.commit(value) {
        Err(err) => Ending::Refused(text_banner(&err)),
        Ok(None) => Ending::Nothing,
        Ok(Some(edit)) => Ending::Apply(edit),
    }
}

/// Applies a session's edit. An Element's SetText is only checked here, so its cap refusal
/// arrives as doc.apply's Err; every Err maps through text_banner and the board is unchanged.
pub fn land(doc: &mut Document, edit: Edit, m: &dyn TextMeasure) -> Result<bool, SharedString> {
    doc.apply(edit, m).map_err(|err| text_banner(&err))
}
