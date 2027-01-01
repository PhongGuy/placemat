//! The pure parts of in-place text editing: where the overlay sits on the canvas, what a
//! session opens with, and what ending it does to the document.

use gpui_kit::SharedString;
use gpui_kit::base::input::TextareaState;
use placemat_core::board::{
    Align, Board, Element, ElementId, FontFamily, Kind, LABEL_FONT, Limit, Stroke,
    TEXT_LINE_CHARS_MAX, TEXT_LINES_MAX,
};
use placemat_core::edit::{Document, Edit, EditError, TextTarget};
use placemat_core::scene::{Camera, LABEL_MIN_PX, Scene, TextMeasure, WrappedLabel, label_px};

use crate::viewer::editor::refusal;

/// The kit's caret width (gpui-base input/base/blink_cursor.rs:8, not exported).
const CARET_PX: f32 = 1.0;

/// How close the caret may come to the input's right edge before the kit scrolls it into
/// view, in screen px (gpui-base's `RIGHT_MARGIN` in input/base/element.rs, not exported).
const KIT_SCROLL_MARGIN_PX: f32 = 10.0;

/// How many spaces apart the kit's tab stops are (gpui-base's default `TabSize`).
const KIT_TAB_SPACES: f32 = 2.0;

/// The room the box keeps past the widest line on a display of `scale` device pixels per
/// logical pixel: the caret, one device pixel, and the kit's scroll margin, so the input never
/// scrolls and clips the first glyph while the caret sits at a line's end.
pub fn overlay_slack(scale: f64) -> f32 {
    CARET_PX + (1.0 / scale) as f32 + KIT_SCROLL_MARGIN_PX
}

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
    /// How each line sits within the block's width.
    pub align: Align,
}

impl Placement {
    /// Left-aligned text in `family` at `world_size`, with its `anchor` point on `at`.
    pub fn new(at: (f64, f64), anchor: Anchor, family: FontFamily, world_size: f32) -> Self {
        Self {
            at,
            anchor,
            family,
            world_size,
            align: Align::Left,
        }
    }

    /// The same placement with its lines aligned by `align`.
    #[must_use]
    pub fn aligned(self, align: Align) -> Self {
        Self { align, ..self }
    }

    /// The size the overlay sets this text in under `camera`: the canvas's label size, floored
    /// at LABEL_MIN_PX so text too small to paint stays editable.
    pub fn font_px(self, camera: Camera) -> f32 {
        label_px(self.world_size, camera.zoom).unwrap_or(LABEL_MIN_PX)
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
    /// Width: the widest line plus `overlay_slack`, or what wraps a label as core does.
    pub width: f32,
    /// Height: one line height per line.
    pub height: f32,
    /// The font size the overlay sets its text in.
    pub font_px: f32,
    /// The distance between baselines.
    pub line_height: f32,
}

impl OverlayRect {
    /// This box, laid out for `p` under `camera`, for text whose widest line paints `painted` px
    /// wide: it opens where the canvas aligns that line within the block, and grows to hold it.
    /// It never shrinks.
    #[must_use]
    pub fn painted(self, painted: f32, p: Placement, camera: Camera, scale: f64) -> OverlayRect {
        let slack = overlay_slack(scale);
        let measured = self.width - slack;
        // The block goes on scaling with the zoom where the type size is clamped, so on screen it
        // is not always as wide as the text measured at the overlay's size.
        let block = (f64::from(measured) * f64::from(p.world_size) * camera.zoom
            / f64::from(self.font_px)) as f32;
        let corner = match p.anchor {
            Anchor::TopLeft => self.left,
            Anchor::Centre => self.left - (block - measured) / 2.0,
        };
        let shift = match p.align {
            Align::Center => (block - painted) / 2.0,
            Align::Right => block - painted,
            Align::Left | _ => 0.0,
        };
        OverlayRect {
            left: corner + shift,
            width: self.width.max(painted + slack),
            ..self
        }
    }
}

/// The overlay for `text` placed by `p` under `camera` on a display of `scale` device pixels
/// per logical pixel. The box fits the text plus `overlay_slack`.
pub fn overlay_rect(
    text: &str,
    p: Placement,
    camera: Camera,
    scale: f64,
    m: &dyn TextMeasure,
) -> OverlayRect {
    let font_px = p.font_px(camera);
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
        width: text_width + overlay_slack(scale),
        height,
        font_px,
        line_height,
    }
}

/// The overlay's width in screen px for a label wrapped at `width` world units: `width` in type
/// of `font_px`, plus the margin the kit keeps free.
pub fn wrap_box_px(width: f32, font_px: f32, world_size: f32) -> f32 {
    width * font_px / world_size + KIT_SCROLL_MARGIN_PX
}

/// The overlay for a label core breaks into rows, the widest of which paints `painted` px wide:
/// as wide as the kit needs to wrap as core does, its text's middle on `p`'s anchor.
pub fn wrapped_rect(
    label: &WrappedLabel,
    painted: f32,
    p: Placement,
    camera: Camera,
    m: &dyn TextMeasure,
) -> OverlayRect {
    let font_px = p.font_px(camera);
    let line_height = m.line_height(font_px, p.family);
    let height = label.rows.len() as f32 * line_height;
    let (x, y) = camera.to_screen(p.at);
    OverlayRect {
        // By the painted rows: the box is wider than they are, by what the wrap leaves free.
        left: x as f32 - painted / 2.0,
        top: y as f32 - height / 2.0,
        width: wrap_box_px(label.width, font_px, p.world_size),
        height,
        font_px,
        line_height,
    }
}

/// The rows `input` shows, top to bottom, each with its trailing blanks and without its newline.
pub fn kit_rows(input: &TextareaState) -> Vec<String> {
    let value = input.value();
    let map = input.display_map();
    let count = map.display_row_count();
    // Each row runs to where the next one starts, and the last to the end of the value.
    let start = |row| {
        if row < count {
            map.display_row_column_to_offset(row, 0)
        } else {
            value.len()
        }
    };
    (0..count)
        .map(|row| {
            let text = value.get(start(row)..start(row + 1)).unwrap_or_default();
            text.strip_suffix('\n').unwrap_or(text).to_owned()
        })
        .collect()
}

/// The width of `row` as the kit shows it, given the `width` of text without tabs: each tab runs
/// to the next stop, counted from the row's start (gpui-base's tab_stops.rs, not exported).
pub fn kit_row_width(row: &str, width: impl Fn(&str) -> f32) -> f32 {
    let stop = KIT_TAB_SPACES * width(" ");
    if stop <= 0.0 {
        return width(row);
    }
    let mut pieces = row.split('\t');
    let first = width(pieces.next().unwrap_or_default());
    pieces.fold(first, |x, piece| {
        // Text that ends a hair short of a stop counts as on it, and its tab takes a whole one.
        let snap = (x * 1e-4).clamp(0.01, 0.5);
        stop * (((x + snap) / stop).floor() + 1.0) + width(piece)
    })
}

/// Whether window x `at` lies past rows that start at `left` and are at most `widest` wide, and
/// past the caret after them: `at > left + widest + CARET_PX`.
pub fn past_rows(at: f32, left: f32, widest: f32) -> bool {
    at > left + widest + CARET_PX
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
/// A free text opens at its corner in its family, hiding the element when it is already on
/// the board; a box or arrow opens its label centred where the canvas centres it, hiding only
/// the label. Lines and freehand carry no text.
pub fn session_start(board: &Board, target: &TextTarget, m: &dyn TextMeasure) -> Option<Start> {
    let (element, on_board) = match target {
        TextTarget::New(draft) => (&**draft, false),
        TextTarget::Element(id) => (board.get(id)?, true),
        _ => return None,
    };
    let (name, label) = match &element.kind {
        Kind::Text(t) => {
            let at = (f64::from(t.at.x), f64::from(t.at.y));
            let world_size = f32::from(t.font.size) / 10.0;
            return Some(Start {
                text: t.content.clone(),
                placement: Placement::new(at, Anchor::TopLeft, t.font.family, world_size)
                    .aligned(t.font.align),
                hidden: on_board.then(|| Hidden::Element(element.id.clone())),
                name: "Edit text",
                stroke: element.stroke,
            });
        }
        Kind::Rect(b) => ("Label of rectangle", &b.label),
        Kind::Ellipse(b) => ("Label of ellipse", &b.label),
        Kind::Diamond(b) => ("Label of diamond", &b.label),
        Kind::Arrow(a) => ("Label of arrow", &a.label),
        Kind::Line(_) | Kind::Freedraw(_) | _ => return None,
    };
    let world_size = f32::from(LABEL_FONT.size) / 10.0;
    Some(Start {
        text: label.clone().unwrap_or_default(),
        placement: Placement::new(
            label_centre(element, board, world_size, m)?,
            Anchor::Centre,
            LABEL_FONT.family,
            world_size,
        )
        .aligned(LABEL_FONT.align),
        hidden: on_board.then(|| Hidden::Label(element.id.clone())),
        name,
        stroke: element.stroke,
    })
}

/// The world point the canvas centres `element`'s label on, read back from the scene: a
/// one-character probe label is drafted, and its block's middle is the centre.
fn label_centre(
    element: &Element,
    board: &Board,
    world_size: f32,
    m: &dyn TextMeasure,
) -> Option<(f64, f64)> {
    let mut probe = element.clone();
    match &mut probe.kind {
        Kind::Rect(b) | Kind::Ellipse(b) | Kind::Diamond(b) => b.label = Some("x".to_owned()),
        Kind::Arrow(a) => a.label = Some("x".to_owned()),
        Kind::Line(_) | Kind::Text(_) | Kind::Freedraw(_) | _ => return None,
    }
    let draft = Scene::draft(&probe, board, m);
    let label = draft.geometry.label?;
    let half_w = m.line_width("x", world_size, LABEL_FONT.family) / 2.0;
    let half_h = m.line_height(world_size, LABEL_FONT.family) / 2.0;
    Some((
        draft.origin.0 + f64::from(label.at.0 as f32 + half_w),
        draft.origin.1 + f64::from(label.at.1 as f32 + half_h),
    ))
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
    /// Leave the board as it is: the text is unchanged, or a new text was left blank.
    Nothing,
    /// The edited element is no longer on the board.
    Gone,
    /// The text is refused; the banner says why.
    Refused(SharedString),
}

/// What ending a session on `target` with `value` does, when its input held `opened` at the
/// start. An element that has left the board is gone; a value left as it was does nothing;
/// otherwise the target's commit decides, and a refused commit carries its banner.
pub fn ending(doc: &Document, target: &TextTarget, opened: &str, value: &str) -> Ending {
    if let TextTarget::Element(id) = target
        && doc.board().get(id).is_none()
    {
        return Ending::Gone;
    }
    // Before the commit: a file may hold a label that a commit would drop, rewrite or refuse.
    if value == opened {
        return Ending::Nothing;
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
