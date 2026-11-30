//! One frame's worth of board: the visible elements mapped onto the canvas, and the
//! accessibility leaf each of them publishes.

use gpui_kit::accesskit::{self, Role};
use placemat_core::board::{Board, Element, ElementId, Kind};
use placemat_core::edit::Selection;
use placemat_core::scene::{Camera, Detail, Rect, Scene, Visible, detail};
use placemat_core::text;

/// A visible element placed on the canvas.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// The element's id.
    pub id: ElementId,
    /// The element's position in the board's paint order.
    pub rank: u32,
    /// The element's bounds in canvas-relative logical pixels.
    pub screen: Rect,
    /// How much of the element to draw at this zoom.
    pub detail: Detail,
}

/// `v` mapped through `camera`, its detail chosen by its larger side on screen.
fn item(v: &Visible<'_>, camera: Camera) -> Item {
    let (x0, y0) = camera.to_screen((v.bounds.x0, v.bounds.y0));
    let (x1, y1) = camera.to_screen((v.bounds.x1, v.bounds.y1));
    let screen = Rect::new(x0, y0, x1, y1);
    Item {
        id: v.id.clone(),
        rank: v.rank,
        screen,
        detail: detail(screen.width().max(screen.height()) as f32),
    }
}

/// Every element a `viewport`-sized canvas shows through `camera`, in paint order, each with
/// its placement on the canvas.
pub fn cull(
    scene: &Scene,
    camera: Camera,
    viewport: (f64, f64),
) -> impl Iterator<Item = (Visible<'_>, Item)> {
    cull_moved(scene, camera, viewport, (0.0, 0.0), |_| false)
}

/// Like [`cull`], but every element `moved` accepts is shifted by `offset` world units first,
/// so a dragged selection is culled and placed where its preview draws.
pub fn cull_moved<'a>(
    scene: &'a Scene,
    camera: Camera,
    viewport: (f64, f64),
    offset: (f64, f64),
    moved: impl Fn(&ElementId) -> bool + 'a,
) -> impl Iterator<Item = (Visible<'a>, Item)> {
    scene
        .visible_moved(camera.view(viewport), offset, moved)
        .map(move |v| {
            let placed = item(&v, camera);
            (v, placed)
        })
}

/// Names the canvas node `board-canvas` (author id) and `Board` (label). Session trees carry
/// only author ids, so this is how they find the canvas; `board` stays the editor div's alone.
pub fn canvas_info(node: &mut accesskit::Node) {
    node.set_author_id("board-canvas".to_owned());
    node.set_label("Board".to_owned());
}

/// The accessibility author id of the element `id`: `shape-<id>`.
pub fn leaf_id(id: &ElementId) -> String {
    format!("shape-{}", id.as_str())
}

/// The accessibility role for an element kind: boxes group, text labels, strokes are images.
pub fn leaf_role(kind: &Kind) -> Role {
    match kind {
        Kind::Rect(_) | Kind::Ellipse(_) | Kind::Diamond(_) => Role::Group,
        Kind::Text(_) => Role::Label,
        Kind::Line(_) | Kind::Arrow(_) | Kind::Freedraw(_) => Role::Image,
        _ => Role::Group,
    }
}

/// The longest leaf name, in chars.
const NAME_MAX_CHARS: usize = 256;

/// The first line of the element's label or content, cut to 256 source chars with hidden code
/// points shown as tags; `<Kind> <id>` when it has none or it is empty.
pub fn leaf_name(e: &Element) -> String {
    let (kind, text) = match &e.kind {
        Kind::Rect(b) => ("Rect", b.label.as_deref()),
        Kind::Ellipse(b) => ("Ellipse", b.label.as_deref()),
        Kind::Diamond(b) => ("Diamond", b.label.as_deref()),
        Kind::Line(_) => ("Line", None),
        Kind::Arrow(a) => ("Arrow", a.label.as_deref()),
        Kind::Text(t) => ("Text", Some(t.content.as_str())),
        Kind::Freedraw(_) => ("Freedraw", None),
        _ => ("Shape", None),
    };
    let first = text
        .and_then(|t| t.split('\n').next())
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .unwrap_or_default();
    if first.is_empty() {
        format!("{kind} {}", e.id.as_str())
    } else {
        let capped: String = first.chars().take(NAME_MAX_CHARS).collect();
        text::display(&capped)
    }
}

/// `screen` moved onto the window by the canvas corner, a zero-extent axis widened to 1 px
/// about its centre, clipped to `canvas`, times `scale`; None when nothing is left.
pub fn leaf_bounds(screen: Rect, canvas: Rect, scale: f64) -> Option<accesskit::Rect> {
    // A stroke never paints under 1 px, so a flat line or a point gets a leaf that wide.
    let widen = |a: f64, b: f64| if a == b { (a - 0.5, b + 0.5) } else { (a, b) };
    let (sx0, sx1) = widen(screen.x0, screen.x1);
    let (sy0, sy1) = widen(screen.y0, screen.y1);
    let x0 = (sx0 + canvas.x0).max(canvas.x0);
    let y0 = (sy0 + canvas.y0).max(canvas.y0);
    let x1 = (sx1 + canvas.x0).min(canvas.x1);
    let y1 = (sy1 + canvas.y0).min(canvas.y1);
    (x0 < x1 && y0 < y1).then_some(accesskit::Rect {
        x0: x0 * scale,
        y0: y0 * scale,
        x1: x1 * scale,
        y1: y1 * scale,
    })
}

/// One accessibility leaf, as the element pushes it.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct Leaf {
    /// The author id, `shape-<id>`.
    pub author: String,
    /// The role for the element's kind.
    pub role: Role,
    /// The element's name.
    pub name: String,
    /// Window bounds in device pixels.
    pub bounds: accesskit::Rect,
    /// Whether the element is in the selection.
    pub selected: bool,
}

/// One leaf per item, in `items` order (paint order), marked selected when `selection` holds
/// it; an item missing from `board` or wholly off `canvas` (window logical px) is skipped.
pub fn leaves(
    items: &[Item],
    board: &Board,
    selection: &Selection,
    canvas: Rect,
    scale: f64,
) -> Vec<Leaf> {
    items
        .iter()
        .filter_map(|item| {
            let e = board.get(&item.id)?;
            Some(Leaf {
                author: leaf_id(&item.id),
                role: leaf_role(&e.kind),
                name: leaf_name(e),
                bounds: leaf_bounds(item.screen, canvas, scale)?,
                selected: selection.contains(&item.id),
            })
        })
        .collect()
}
