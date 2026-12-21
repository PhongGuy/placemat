//! A framed view through the public API: the PNG decodes at the size it reports, and a view
//! past the pixel limits is refused.

use placemat_core::board::{Board, Boxed, Element, ElementId, Kind, Point, Seed, Size, ZKey};
use placemat_core::export::{self, Cap, ExportError, Options, View};
use placemat_core::scene::Rect;
use resvg::tiny_skia::Pixmap;

fn plain_box() -> Board {
    let mut b = Board::new();
    let e = Element::new(
        ElementId::new("a").unwrap(),
        Seed::new(1).unwrap(),
        ZKey::new("a1").unwrap(),
        Kind::Rect(Boxed::new(Point::new(0, 0), Size::new(200, 100))),
    );
    b.insert(e).unwrap();
    b
}

#[test]
fn a_view_decodes_at_the_size_it_reports() {
    let b = plain_box();
    for view in [
        View::new(None, 1568),
        View::new(None, 300),
        View::new(Some(Rect::new(10.0, 10.0, 60.0, 35.0)), 1568),
    ] {
        let (png, shown) = export::render_view(&b, &view, &Options::default(), &|| false).unwrap();
        let p = Pixmap::decode_png(&png).unwrap();
        assert_eq!(
            (p.width(), p.height()),
            (shown.width, shown.height),
            "{view:?}"
        );
        assert!(
            shown.width.max(shown.height) <= view.max_side && shown.scale <= 2.0,
            "{view:?}: {shown:?}"
        );
    }
}

#[test]
fn a_view_past_the_pixel_limits_is_too_large() {
    let wide = View::new(Some(Rect::new(0.0, 0.0, 20_000.0, 10.0)), 100_000);
    let r = export::render_view(&plain_box(), &wide, &Options::default(), &|| false);
    assert!(
        matches!(
            r,
            Err(ExportError::TooLarge {
                width: 40_000,
                height: 20,
                cap: Cap::Pixels
            })
        ),
        "{r:?}"
    );
}

#[test]
fn a_stop_at_once_cancels_before_any_element_is_built() {
    // Thousands of cross-hatched boxes the size of the worst board: building every one's fill
    // lines takes seconds and gigabytes, so only a stop asked before any of them is this quick.
    let b = super::worst::hatched(3000);
    let asked = std::cell::Cell::new(0);
    let stop = || {
        asked.set(asked.get() + 1);
        true
    };
    let start = std::time::Instant::now();
    let r = export::render_view(&b, &View::new(None, 1568), &Options::default(), &stop);
    let took = start.elapsed();
    assert!(matches!(r, Err(ExportError::Cancelled)), "{r:?}");
    assert_eq!(asked.get(), 1, "the first ask cancels");
    assert!(took.as_secs_f64() < 2.0, "took {took:?}");
}
