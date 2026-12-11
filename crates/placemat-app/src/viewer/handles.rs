//! The handle target as the canvas paints it: its outline and its resize handle squares.

use gpui_kit::CursorStyle;
use placemat_core::board::{Board, Element, ElementId, Kind};
use placemat_core::edit::{Handle, OUTLINE_GAP_PX, handles};
use placemat_core::scene::{Camera, Rect, TextMeasure};

/// The side of a handle square, in screen pixels.
pub const HANDLE_PX: f64 = 8.0;

/// The handle target as the canvas paints it, in canvas-relative logical pixels.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct Focus {
    /// The element's id.
    pub id: ElementId,
    /// Its outline when it replaces the scene-bounds one, else None.
    pub outline: Option<Rect>,
    /// Each handle as a HANDLE_PX square centred on its `handles()` centre.
    pub squares: Vec<(Handle, Rect)>,
}

/// `e` at `camera`; `draft` is the resize draft's world bounds while one is dragged, and
/// `offset` the move preview's world offset, which the canvas paints `e` shifted by. Bound
/// arrow ends resolve against `board`, measuring text targets with `m`.
pub fn focus(
    e: &Element,
    board: &Board,
    m: &dyn TextMeasure,
    draft: Option<Rect>,
    offset: (f64, f64),
    camera: Camera,
) -> Focus {
    // Every world point goes through the preview offset first, so a moved element's
    // outline and handles land where its shape paints, as `frame::cull_moved` places it.
    let at = |(x, y): (f64, f64)| camera.to_screen((x + offset.0, y + offset.1));
    let screen = |r: Rect| {
        let (x0, y0) = at((r.x0, r.y0));
        let (x1, y1) = at((r.x1, r.y1));
        Rect::new(x0, y0, x1, y1)
    };
    // A box outlines its geometry rather than its rough strokes, and a dragged line or
    // arrow its draft; anything else keeps the scene-bounds outline.
    let world = match &e.kind {
        Kind::Rect(b) | Kind::Ellipse(b) | Kind::Diamond(b) => {
            let (x0, y0) = (f64::from(b.at.x), f64::from(b.at.y));
            let (x1, y1) = (x0 + f64::from(b.size.w), y0 + f64::from(b.size.h));
            Some(Rect::new(x0, y0, x1, y1))
        }
        Kind::Line(_) | Kind::Arrow(_) => draft,
        Kind::Text(_) | Kind::Freedraw(_) => None,
        _ => None,
    };
    let g = OUTLINE_GAP_PX;
    let outline = world
        .map(screen)
        .map(|r| Rect::new(r.x0 - g, r.y0 - g, r.x1 + g, r.y1 + g));
    let half = HANDLE_PX / 2.0;
    let squares = handles(e, board, m, camera.zoom)
        .into_iter()
        .map(|(h, c)| {
            let (x, y) = at(c);
            (h, Rect::new(x - half, y - half, x + half, y + half))
        })
        .collect();
    Focus {
        id: e.id.clone(),
        outline,
        squares,
    }
}

/// The pointer shape over handle `h`: a box handle points along its drag axis, and a line
/// or arrow end, which moves freely, shows a crosshair.
pub fn cursor(h: Handle) -> CursorStyle {
    match h {
        Handle::Nw | Handle::Se => CursorStyle::ResizeUpLeftDownRight,
        Handle::Ne | Handle::Sw => CursorStyle::ResizeUpRightDownLeft,
        Handle::N | Handle::S => CursorStyle::ResizeUpDown,
        Handle::E | Handle::W => CursorStyle::ResizeLeftRight,
        Handle::Start | Handle::End => CursorStyle::Crosshair,
        _ => CursorStyle::Arrow,
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::CursorStyle;
    use placemat_core::board::{
        Board, Boxed, Element, ElementId, Kind, Path, Point, Seed, Size, ZKey,
    };
    use placemat_core::edit::{Handle, handles};
    use placemat_core::scene::{Camera, FixedAdvance, Rect};

    use super::{cursor, focus};

    const MEASURE: FixedAdvance = FixedAdvance::new(0.5, 1.25);

    fn el(kind: Kind) -> Element {
        Element::new(
            ElementId::new("a").unwrap(),
            Seed::new(1).unwrap(),
            ZKey::new("a1").unwrap(),
            kind,
        )
    }

    fn boxed(x: i32, y: i32, w: i32, h: i32) -> Element {
        el(Kind::Rect(Boxed::new(Point::new(x, y), Size::new(w, h))))
    }

    #[test]
    fn a_box_outline_is_its_geometric_box_four_pixels_out() {
        let f = focus(
            &boxed(480, 120, 200, 100),
            &Board::new(),
            &MEASURE,
            None,
            (0.0, 0.0),
            Camera::new((400.0, 100.0), 2.0),
        );
        assert_eq!(f.outline, Some(Rect::new(156.0, 36.0, 564.0, 244.0)));
    }

    #[test]
    fn each_handle_is_an_eight_pixel_square_on_its_core_centre() {
        let e = boxed(480, 120, 200, 100);
        let f = focus(
            &e,
            &Board::new(),
            &MEASURE,
            None,
            (0.0, 0.0),
            Camera::new((0.0, 0.0), 1.0),
        );
        let se = f
            .squares
            .iter()
            .find(|(h, _)| *h == Handle::Se)
            .map(|(_, r)| *r);
        assert_eq!(se, Some(Rect::new(680.0, 220.0, 688.0, 228.0)));
        let want = handles(&e, &Board::new(), &MEASURE, 1.0);
        assert_eq!(f.squares.len(), want.len());
        for ((h, r), (k, c)) in f.squares.iter().zip(&want) {
            assert_eq!(h, k);
            assert_eq!(((r.x0 + r.x1) / 2.0, (r.y0 + r.y1) / 2.0), *c);
        }
    }

    #[test]
    fn a_moved_box_carries_its_outline_and_handles_by_the_preview_offset() {
        let (e, cam) = (boxed(480, 120, 200, 100), Camera::new((400.0, 100.0), 2.0));
        let idle = focus(&e, &Board::new(), &MEASURE, None, (0.0, 0.0), cam);
        let moved = focus(&e, &Board::new(), &MEASURE, None, (30.0, -10.0), cam);
        // Thirty world units right and ten up are 60 px and 20 px at zoom 2.
        let by = |r: Rect| Rect::new(r.x0 + 60.0, r.y0 - 20.0, r.x1 + 60.0, r.y1 - 20.0);
        assert_eq!(moved.outline, idle.outline.map(by));
        let want: Vec<_> = idle.squares.iter().map(|(h, r)| (*h, by(*r))).collect();
        assert_eq!(moved.squares, want);
    }

    #[test]
    fn a_negative_size_box_outlines_its_normalised_box() {
        let f = focus(
            &boxed(100, 100, -50, -20),
            &Board::new(),
            &MEASURE,
            None,
            (0.0, 0.0),
            Camera::new((0.0, 0.0), 1.0),
        );
        assert_eq!(f.outline, Some(Rect::new(46.0, 76.0, 104.0, 104.0)));
    }

    #[test]
    fn a_line_keeps_the_scene_outline_until_a_draft_gives_bounds() {
        let points = vec![Point::new(0, 0), Point::new(1000, 0)];
        let line = el(Kind::Line(Path::new(Point::new(10, 20), points)));
        let cam = Camera::new((0.0, 0.0), 1.0);
        let idle = focus(&line, &Board::new(), &MEASURE, None, (0.0, 0.0), cam);
        assert_eq!(idle.outline, None);
        let ends: Vec<Handle> = idle.squares.iter().map(|(h, _)| *h).collect();
        assert_eq!(ends, [Handle::Start, Handle::End]);
        let dragged = focus(
            &line,
            &Board::new(),
            &MEASURE,
            Some(Rect::new(10.0, 18.0, 110.0, 22.0)),
            (0.0, 0.0),
            cam,
        );
        assert_eq!(dragged.outline, Some(Rect::new(6.0, 14.0, 114.0, 26.0)));
    }

    #[test]
    fn each_handle_points_the_cursor_along_its_drag() {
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
        let got: Vec<CursorStyle> = all.into_iter().map(cursor).collect();
        let want = [
            CursorStyle::ResizeUpLeftDownRight,
            CursorStyle::ResizeUpDown,
            CursorStyle::ResizeUpRightDownLeft,
            CursorStyle::ResizeLeftRight,
            CursorStyle::ResizeUpLeftDownRight,
            CursorStyle::ResizeUpDown,
            CursorStyle::ResizeUpRightDownLeft,
            CursorStyle::ResizeLeftRight,
            CursorStyle::Crosshair,
            CursorStyle::Crosshair,
        ];
        assert_eq!(got, want);
    }
}
