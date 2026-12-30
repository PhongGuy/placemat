//! One frame's worth of board: the visible elements mapped onto the canvas, and the
//! accessibility leaf each of them publishes.

use gpui_kit::accesskit::{self, Role};
use placemat_core::board::{Board, Element, ElementId, Kind, TEXT_LINE_CHARS_MAX, TEXT_LINES_MAX};
use placemat_core::edit::{Handle, Selection};
use placemat_core::scene::{Camera, Detail, Rect, Scene, Visible, detail};
use placemat_core::text;

use crate::viewer::handles::Focus;

/// A visible element placed on the canvas, borrowing its id from the scene for one prepaint.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct Item<'a> {
    /// The element's id.
    pub id: &'a ElementId,
    /// The element's position in the board's paint order.
    pub rank: u32,
    /// The element's bounds in canvas-relative logical pixels.
    pub screen: Rect,
    /// How much of the element to draw at this zoom.
    pub detail: Detail,
}

/// `v` mapped through `camera`, its detail chosen by its larger side on screen.
pub(crate) fn item<'a>(v: &Visible<'a>, camera: Camera) -> Item<'a> {
    let (x0, y0) = camera.to_screen((v.bounds.x0, v.bounds.y0));
    let (x1, y1) = camera.to_screen((v.bounds.x1, v.bounds.y1));
    let screen = Rect::new(x0, y0, x1, y1);
    Item {
        id: v.id,
        rank: v.rank,
        screen,
        detail: detail(screen.width().max(screen.height()) as f32),
    }
}

/// Every element a `viewport`-sized canvas shows through `camera`, in paint order, each with
/// its placement on the canvas. Every element `moved` accepts is shifted by `offset` world
/// units first, so a dragged selection is culled and placed where its preview draws.
pub fn cull_moved<'a>(
    scene: &'a Scene,
    camera: Camera,
    viewport: (f64, f64),
    offset: (f64, f64),
    moved: impl Fn(&ElementId) -> bool + 'a,
) -> impl Iterator<Item = (Visible<'a>, Item<'a>)> {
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

/// The mark that ends a name whose label goes on past what the name shows.
const CUT_MARK: char = '\u{2026}';

/// The first line of the element's label or content, cut to 256 source chars with hidden code
/// points shown as tags; `<Kind> <id>` when that line is empty. When the line is cut or a later
/// line has text, the name ends in `…` and the tag of the first hidden code point it drops.
/// A label with a word mixing lookalike scripts ends in the scripts and the first such word,
/// such as ` (mixes Latin and Cyrillic in "pаypal")`.
pub fn leaf_name(e: &Element) -> String {
    let (kind, text) = label_of(e);
    let mut lines = source_lines(text.unwrap_or_default());
    let first = lines.next().unwrap_or_default();
    let capped: String = first.chars().take(NAME_MAX_CHARS).collect();
    let mut name = if first.is_empty() {
        format!("{kind} {}", e.id.as_str())
    } else {
        text::display(&capped)
    };
    // What the name drops is the first line's tail and every later line; the first hidden
    // code point in it, in reading order, is tagged after the mark.
    let later: Vec<&str> = lines.filter(|l| !l.is_empty()).collect();
    if capped.len() < first.len() || !later.is_empty() {
        let hidden =
            text::first_hidden_past(first, NAME_MAX_CHARS).or_else(|| first_hidden(&later));
        push_cut(&mut name, hidden);
    }
    name.push_str(&mixed_scripts(text.unwrap_or_default()));
    name
}

/// The longest description, in source chars with newlines counted: the most a board text holds.
const DESCRIPTION_MAX_CHARS: usize = TEXT_LINES_MAX * TEXT_LINE_CHARS_MAX;

/// The element's whole label or content, its lines joined by `\n` with hidden code points
/// shown as tags, cut to 4096 source chars like `leaf_name` cuts (`…` and the first dropped
/// hidden code point's tag); None when `leaf_name` already shows all of it.
pub fn leaf_description(e: &Element) -> Option<String> {
    let lines: Vec<&str> = source_lines(label_of(e).1?).collect();
    let (first, later) = lines.split_first()?;
    if first.chars().nth(NAME_MAX_CHARS).is_none() && later.iter().all(|l| l.is_empty()) {
        return None;
    }
    // Spend the cap line by line, each newline costing one char; the line it runs out in is
    // cut, and the mark goes on only when the dropped part holds text.
    let mut left = DESCRIPTION_MAX_CHARS;
    let mut out = String::new();
    for (i, line) in lines.iter().enumerate() {
        if i > 0 {
            if left == 0 {
                let dropped = &lines[i..];
                if dropped.iter().any(|l| !l.is_empty()) {
                    push_cut(&mut out, first_hidden(dropped));
                }
                break;
            }
            out.push('\n');
            left -= 1;
        }
        let kept: String = line.chars().take(left).collect();
        out.push_str(&text::display(&kept));
        if kept.len() < line.len() {
            let hidden =
                text::first_hidden_past(line, left).or_else(|| first_hidden(&lines[i + 1..]));
            push_cut(&mut out, hidden);
            break;
        }
        left -= line.chars().count();
    }
    Some(out)
}

/// The kind word and the label or content text of `e`, which the name and description share.
fn label_of(e: &Element) -> (&'static str, Option<&str>) {
    match &e.kind {
        Kind::Rect(b) => ("Rect", b.label.as_deref()),
        Kind::Ellipse(b) => ("Ellipse", b.label.as_deref()),
        Kind::Diamond(b) => ("Diamond", b.label.as_deref()),
        Kind::Line(_) => ("Line", None),
        Kind::Arrow(a) => ("Arrow", a.label.as_deref()),
        Kind::Text(t) => ("Text", Some(t.content.as_str())),
        Kind::Freedraw(_) => ("Freedraw", None),
        _ => ("Shape", None),
    }
}

/// `text` split on `\n`, each line with a trailing `\r` stripped.
fn source_lines(text: &str) -> impl Iterator<Item = &str> {
    text.split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
}

/// The first hidden code point of `lines`, in reading order.
fn first_hidden(lines: &[&str]) -> Option<char> {
    lines.iter().find_map(|l| text::first_hidden_past(l, 0))
}

/// Ends `out` with the cut mark and, when the cut dropped one, the hidden code point's tag.
fn push_cut(out: &mut String, hidden: Option<char>) {
    out.push(CUT_MARK);
    if let Some(c) = hidden {
        out.push_str(&text::tag(c));
    }
}

/// The most source chars of a flagged word the name quotes.
const QUOTED_WORD_MAX_CHARS: usize = 32;

/// ` (mixes A and B in "word")` or ` (mixes A, B and C in "word")` for the scripts a label's
/// flagged words mix, or a generic form when they name fewer than two; empty when no word is
/// flagged. The word is the first flagged one, its first 32 source chars with hidden code
/// points shown as tags.
fn mixed_scripts(label: &str) -> String {
    let Some(word) = text::lookalike_words(label)
        .next()
        .and_then(|r| label.get(r))
    else {
        return String::new();
    };
    let quoted: String = word.chars().take(QUOTED_WORD_MAX_CHARS).collect();
    let quoted = text::display(&quoted);
    let names = text::lookalike_scripts(label);
    match names.split_last() {
        Some((last, head)) if !head.is_empty() => {
            format!(" (mixes {} and {last} in \"{quoted}\")", head.join(", "))
        }
        _ => format!(" (mixes lookalike scripts in \"{quoted}\")"),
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
    /// The author id, `shape-<id>` or a handle's `handle-<id>-<suffix>`.
    pub author: String,
    /// The role for the element's kind.
    pub role: Role,
    /// The element's name.
    pub name: String,
    /// The element's full label when the name cannot show all of it.
    pub description: Option<String>,
    /// Window bounds in device pixels.
    pub bounds: accesskit::Rect,
    /// Whether the element is in the selection.
    pub selected: bool,
}

/// One leaf per item, in `items` order (paint order), marked selected when `selection` holds
/// it; an item missing from `board` or wholly off `canvas` (window logical px) is skipped.
pub fn leaves(
    items: &[Item<'_>],
    board: &Board,
    selection: &Selection,
    canvas: Rect,
    scale: f64,
) -> Vec<Leaf> {
    items
        .iter()
        .filter_map(|item| {
            let e = board.get(item.id)?;
            // Cull before building the label text, so an item off the canvas costs nothing.
            let bounds = leaf_bounds(item.screen, canvas, scale)?;
            Some(Leaf {
                author: leaf_id(item.id),
                role: leaf_role(&e.kind),
                name: leaf_name(e),
                description: leaf_description(e),
                bounds,
                selected: selection.contains(item.id),
            })
        })
        .collect()
}

/// The accessibility author id of `id`'s handle `h`: `handle-<id>-<nw|n|ne|e|se|s|sw|w|start|end>`.
pub fn handle_leaf_id(id: &ElementId, h: Handle) -> String {
    let suffix = match h {
        Handle::Nw => "nw",
        Handle::N => "n",
        Handle::Ne => "ne",
        Handle::E => "e",
        Handle::Se => "se",
        Handle::S => "s",
        Handle::Sw => "sw",
        Handle::W => "w",
        Handle::Start => "start",
        Handle::End => "end",
        _ => "handle",
    };
    format!("handle-{}-{suffix}", id.as_str())
}

/// One leaf per square of `focus`, in its order: role Image, name `Resize handle <suffix>`,
/// bounds through `leaf_bounds(square, canvas, scale)`, never selected; a square wholly off
/// `canvas` is skipped.
pub fn handle_leaves(focus: &Focus, canvas: Rect, scale: f64) -> Vec<Leaf> {
    focus
        .squares
        .iter()
        .filter_map(|(h, square)| {
            let author = handle_leaf_id(&focus.id, *h);
            // The name repeats the id's suffix, so a reader hears which handle it is.
            let suffix = author.rsplit('-').next().unwrap_or_default();
            Some(Leaf {
                name: format!("Resize handle {suffix}"),
                description: None,
                role: Role::Image,
                bounds: leaf_bounds(*square, canvas, scale)?,
                selected: false,
                author,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use gpui_kit::accesskit;
    use placemat_core::board::ElementId;
    use placemat_core::edit::Handle;
    use placemat_core::scene::Rect;

    use super::{handle_leaf_id, handle_leaves};
    use crate::viewer::handles::Focus;

    #[test]
    fn every_handle_has_its_own_suffix() {
        let id = ElementId::new("a").unwrap();
        let all = [
            Handle::Nw,
            Handle::N,
            Handle::Ne,
            Handle::E,
            Handle::Se,
            Handle::S,
            Handle::Sw,
            Handle::W,
            Handle::Start,
            Handle::End,
        ];
        let got: Vec<String> = all.iter().map(|h| handle_leaf_id(&id, *h)).collect();
        let want = [
            "handle-a-nw",
            "handle-a-n",
            "handle-a-ne",
            "handle-a-e",
            "handle-a-se",
            "handle-a-s",
            "handle-a-sw",
            "handle-a-w",
            "handle-a-start",
            "handle-a-end",
        ];
        assert_eq!(got, want);
    }

    #[test]
    fn each_handle_square_publishes_a_leaf_on_the_window() {
        let focus = Focus {
            id: ElementId::new("a").unwrap(),
            outline: None,
            squares: vec![
                (Handle::Se, Rect::new(680.0, 220.0, 688.0, 228.0)),
                (Handle::Start, Rect::new(0.0, 0.0, 8.0, 8.0)),
                (Handle::End, Rect::new(5000.0, 0.0, 5008.0, 8.0)),
            ],
        };
        let canvas = Rect::new(5.0, 7.0, 1285.0, 807.0);
        let leaves = handle_leaves(&focus, canvas, 2.0);
        let ids: Vec<&str> = leaves.iter().map(|l| l.author.as_str()).collect();
        assert_eq!(
            ids,
            ["handle-a-se", "handle-a-start"],
            "off-canvas squares are skipped"
        );
        let want = accesskit::Rect {
            x0: 1370.0,
            y0: 454.0,
            x1: 1386.0,
            y1: 470.0,
        };
        assert_eq!(leaves[0].bounds, want);
        assert_eq!(leaves[0].name, "Resize handle se");
        assert!(leaves.iter().all(|l| !l.selected));
    }
}
