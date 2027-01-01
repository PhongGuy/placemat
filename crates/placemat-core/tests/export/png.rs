//! PNG: its size from the viewBox and the scale, its limits, and a hostile dash.

use std::time::{Duration, Instant};

use placemat_core::board::{
    Board, Boxed, Colour, Dash, Element, ElementId, Fill, FillStyle, Kind, Path, Point, Seed, Size,
    ZKey,
};
use placemat_core::export::{self, Cap, ExportError, Options, PNG_PIXELS_MAX, PNG_SIDE_MAX};
use resvg::tiny_skia::Pixmap;

use crate::util::{svg_of, view_box};

fn one(kind: Kind, width: u16, dash: Dash) -> Board {
    let mut e = Element::new(
        ElementId::new("a").unwrap(),
        Seed::new(1).unwrap(),
        ZKey::new("a1").unwrap(),
        kind,
    );
    (e.stroke.width, e.stroke.dash, e.stroke.roughness) = (width, dash, 0);
    let mut b = Board::new();
    b.insert(e).unwrap();
    b
}

fn square(side: i32) -> Board {
    one(
        Kind::Rect(Boxed::new(Point::new(0, 0), Size::new(side, side))),
        20,
        Dash::Solid,
    )
}

fn decoded(bytes: &[u8]) -> Pixmap {
    Pixmap::decode_png(bytes).unwrap()
}

#[test]
fn one_and_two_x_are_the_view_box_times_the_scale() {
    let b = square(200);
    let [_, _, w, h] = view_box(&svg_of(&b));
    for scale in [1u8, 2] {
        let p = decoded(&export::png(&b, scale, &Options::default()).unwrap());
        let s = f64::from(scale);
        assert_eq!(
            (p.width(), p.height()),
            ((w * s).ceil() as u32, (h * s).ceil() as u32)
        );
    }
}

type Shape = (&'static str, fn(Boxed) -> Kind);

/// A rough outline can be two loops, one over the other, and the fill follows both.
#[test]
fn a_solid_fill_covers_the_middle_of_every_shape_however_rough() {
    let kinds: [Shape; 3] = [
        ("rect", Kind::Rect),
        ("ellipse", Kind::Ellipse),
        ("diamond", Kind::Diamond),
    ];
    for (name, kind) in kinds {
        for (roughness, seed) in [(0, 1), (1, 1), (1, 22), (2, 1), (2, 22)] {
            let mut body = Boxed::new(Point::new(0, 0), Size::new(240, 160));
            body.fill = Fill::Colour {
                colour: Colour::rgb(0xa5, 0xd8, 0xff),
                style: FillStyle::Solid,
            };
            let mut e = Element::new(
                ElementId::new("a").unwrap(),
                Seed::new(seed).unwrap(),
                ZKey::new("a1").unwrap(),
                kind(body),
            );
            e.stroke.roughness = roughness;
            let mut b = Board::new();
            b.insert(e).unwrap();
            let p = decoded(&export::png(&b, 1, &Options::default()).unwrap());
            let mid = p.pixel(p.width() / 2, p.height() / 2).unwrap();
            assert_eq!(
                (mid.red(), mid.green(), mid.blue()),
                (0xa5, 0xd8, 0xff),
                "{name} at roughness {roughness}, seed {seed}"
            );
        }
    }
}

#[test]
fn the_background_is_opaque_white_or_absent() {
    let b = square(200);
    let corner = |o: &Options| {
        decoded(&export::png(&b, 1, o).unwrap())
            .pixel(0, 0)
            .unwrap()
    };
    let white = corner(&Options::default());
    assert_eq!(
        (white.red(), white.green(), white.blue(), white.alpha()),
        (255, 255, 255, 255)
    );
    let mut none = Options::default();
    none.background = None;
    assert_eq!(corner(&none).alpha(), 0);
}

#[test]
fn a_side_past_the_limit_is_too_large_and_never_downscaled() {
    let side = i32::try_from(PNG_SIDE_MAX).unwrap();
    let r = export::png(&square(side), 1, &Options::default());
    assert!(
        matches!(r, Err(ExportError::TooLarge { width, cap: Cap::Pixels, .. }) if width > PNG_SIDE_MAX),
        "{r:?}"
    );
    let r = export::png(&square(side / 2 + 100), 2, &Options::default());
    assert!(
        matches!(
            r,
            Err(ExportError::TooLarge {
                cap: Cap::Pixels,
                ..
            })
        ),
        "{r:?}"
    );
}

#[test]
fn an_area_past_the_pixel_budget_is_too_large() {
    let r = export::png(&square(9000), 1, &Options::default());
    let Err(ExportError::TooLarge { width, height, cap }) = r else {
        panic!("{r:?}")
    };
    assert_eq!(cap, Cap::Pixels);
    assert!(width <= PNG_SIDE_MAX && u64::from(width) * u64::from(height) > PNG_PIXELS_MAX);
}

#[test]
fn an_empty_board_is_refused() {
    assert!(matches!(
        export::png(&Board::new(), 2, &Options::default()),
        Err(ExportError::Empty)
    ));
}

#[test]
fn a_zero_width_dashed_line_renders_quickly_at_its_floored_width() {
    let pts = vec![Point::new(0, 0), Point::new(80_000, 0)];
    let b = one(
        Kind::Line(Path::new(Point::new(0, 0), pts)),
        0,
        Dash::Dashed,
    );
    let svg = svg_of(&b);
    assert!(
        svg.contains(r#"stroke-width="1""#) && svg.contains(r#"stroke-dasharray="4 5""#),
        "{svg}"
    );
    let start = Instant::now();
    let p = decoded(&export::png(&b, 1, &Options::default()).unwrap());
    assert!(
        start.elapsed() < Duration::from_secs(10),
        "{:?}",
        start.elapsed()
    );
    let [x0, y0, ..] = view_box(&svg);
    let (px, py) = ((0.0 - x0) as u32, (0.0 - y0).round() as u32);
    let ink = |x: u32| {
        (py.saturating_sub(1)..=py + 1)
            .map(|y| 255 - p.pixel(x, y).unwrap().red())
            .max()
            .unwrap()
    };
    assert!(ink(px + 2) > 100, "the first dash is drawn");
    assert!(ink(px + 6) < 30, "the first gap is clear");
}
