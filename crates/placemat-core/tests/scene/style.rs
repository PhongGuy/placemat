//! How each op set paints, decided once in core for the screen and the export.

use placemat_core::board::{
    Align, Board, Boxed, Colour, Element, Fill, FillStyle, Kind, LABEL_FONT, Point, Seed, Size,
    Stroke, Text,
};
use placemat_core::scene::{
    HAIRLINE_PX, INK_SIZE_FACTOR, Paint, Scene, SetKind, fill_of, ink_thin, set_paint, set_style,
    sketch_px, stroke_px,
};

use crate::util::{STUB, everything, id, z};

const BLUE: Colour = Colour::rgb(0xa5, 0xd8, 0xff);

fn width(tenths: u16) -> Stroke {
    let mut s = Stroke::default();
    s.width = tenths;
    s
}

fn filled(style: FillStyle) -> Fill {
    Fill::Colour {
        colour: BLUE,
        style,
    }
}

#[test]
fn fills_and_solids_fill_evenodd_and_ink_fills_nonzero() {
    let s = Stroke::default();
    let f = set_style(SetKind::Fill, &s, filled(FillStyle::Solid), 1.0).unwrap();
    assert_eq!(
        (f.colour, f.paint, f.spine),
        (BLUE, Paint::Fill { nonzero: false }, false)
    );
    let solid = set_style(SetKind::Solid, &s, filled(FillStyle::Solid), 1.0).unwrap();
    assert_eq!(
        (solid.colour, solid.paint),
        (s.colour, Paint::Fill { nonzero: false })
    );
    let ink = set_style(SetKind::Ink, &s, Fill::None, 1.0).unwrap();
    assert_eq!(
        (ink.colour, ink.paint, ink.spine),
        (s.colour, Paint::Fill { nonzero: true }, false)
    );
}

#[test]
fn a_fill_set_on_an_unfilled_box_paints_nothing() {
    let s = Stroke::default();
    assert_eq!(set_style(SetKind::Fill, &s, Fill::None, 1.0), None);
    assert_eq!(set_style(SetKind::Sketch, &s, Fill::None, 1.0), None);
    // The paint never depends on the fill, so pricing needs none.
    assert_eq!(
        set_paint(SetKind::Sketch, &s, 1.0),
        (
            Paint::Stroke {
                width: 1.0,
                dashed: false
            },
            false
        )
    );
}

#[test]
fn strokes_take_the_floored_width_and_only_stroke_sets_dash() {
    let hatch = filled(FillStyle::Hachure);
    let zero = width(0);
    assert_eq!(
        set_style(SetKind::Stroke, &zero, hatch, 1.0).unwrap().paint,
        Paint::Stroke {
            width: 1.0,
            dashed: true
        }
    );
    assert_eq!(
        set_style(SetKind::Undashed, &zero, hatch, 1.0)
            .unwrap()
            .paint,
        Paint::Stroke {
            width: 1.0,
            dashed: false
        }
    );
    let sketch = set_style(SetKind::Sketch, &zero, hatch, 1.0).unwrap();
    assert_eq!(
        (sketch.colour, sketch.paint),
        (
            BLUE,
            Paint::Stroke {
                width: 0.5,
                dashed: false
            }
        )
    );
    let four = width(40);
    assert_eq!(
        set_style(SetKind::Stroke, &four, hatch, 1.0).unwrap().paint,
        Paint::Stroke {
            width: 4.0,
            dashed: true
        }
    );
    assert_eq!(
        set_style(SetKind::Sketch, &four, hatch, 1.0).unwrap().paint,
        Paint::Stroke {
            width: 2.0,
            dashed: false
        }
    );
    assert_eq!(
        set_style(SetKind::Stroke, &four, hatch, 2.0).unwrap().paint,
        Paint::Stroke {
            width: 8.0,
            dashed: true
        }
    );
}

#[test]
fn strokes_scale_with_zoom_but_never_vanish() {
    assert_eq!(stroke_px(20, 1.5), 3.0);
    assert_eq!(stroke_px(0, 30.0), 1.0);
    assert_eq!(stroke_px(20, 0.1), 1.0);
    assert_eq!(sketch_px(20, 1.5), 1.5);
    assert_eq!(sketch_px(20, 0.1), 0.5);
}

#[test]
fn the_floors_hold_at_any_zoom() {
    assert_eq!(stroke_px(1, 0.1), 1.0);
    assert_eq!(sketch_px(1, 0.1), 0.5);
    assert_eq!(stroke_px(20, 1.0), 2.0);
    assert_eq!(sketch_px(20, 1.0), 1.0);
}

#[test]
fn ink_under_one_unit_across_paints_its_spine_a_hairline_wide() {
    // Ink is 1.5 times its width across: 0.6 wide is 0.9 across and thin, 0.7 is 1.05.
    let thin = set_style(SetKind::Ink, &width(6), Fill::None, 1.0).unwrap();
    assert_eq!(
        (thin.paint, thin.spine),
        (
            Paint::Stroke {
                width: HAIRLINE_PX,
                dashed: false
            },
            true
        )
    );
    assert!(ink_thin(6, 1.0) && !ink_thin(7, 1.0));
    let wide = set_style(SetKind::Ink, &width(7), Fill::None, 1.0).unwrap();
    assert_eq!(
        (wide.paint, wide.spine),
        (Paint::Fill { nonzero: true }, false)
    );
}

#[test]
fn only_boxes_have_a_fill() {
    let mut body = Boxed::new(Point::new(0, 0), Size::new(10, 10));
    body.fill = filled(FillStyle::Zigzag);
    assert_eq!(fill_of(&Kind::Diamond(body)), filled(FillStyle::Zigzag));
    assert_eq!(
        fill_of(&Kind::Text(Text::new(Point::new(0, 0), "a".into()))),
        Fill::None
    );
}

#[test]
fn a_text_keeps_its_alignment_and_a_box_label_takes_the_label_font_s() {
    let mut t = Text::new(Point::new(0, 0), "a".into());
    t.font.align = Align::Right;
    let mut body = Boxed::new(Point::new(0, 200), Size::new(200, 100));
    body.label = Some("b".into());
    let mut b = Board::new();
    b.insert(Element::new(
        id("t"),
        Seed::new(1).unwrap(),
        z("a1"),
        Kind::Text(t),
    ))
    .unwrap();
    b.insert(Element::new(
        id("r"),
        Seed::new(1).unwrap(),
        z("a2"),
        Kind::Rect(body),
    ))
    .unwrap();
    let aligns: Vec<Align> = Scene::build(&b, &STUB)
        .visible(everything())
        .map(|v| v.geometry.label.as_ref().unwrap().align)
        .collect();
    assert_eq!(aligns, [Align::Right, LABEL_FONT.align]);
}

#[test]
fn ink_under_a_pixel_across_is_thin() {
    // Width 2 units; pick the zoom that makes the ink `d` logical px across.
    let zoom = |d: f64| d / (2.0 * f64::from(INK_SIZE_FACTOR));
    assert!(ink_thin(20, zoom(0.2)), "d 0.2");
    assert!(ink_thin(20, zoom(0.99)), "d 0.99");
    assert!(!ink_thin(20, zoom(1.0)), "d 1.0 is not thin");
    // Width 0 still inks 0.1 units across, so at 20 px per unit it is 2 px and not thin.
    let floor = 20.0 / f64::from(INK_SIZE_FACTOR);
    assert!(!ink_thin(0, floor), "width 0 keeps the 0.1 floor");
}
