//! Building new elements headlessly, the way the tools build them.

use placemat_core::board::LIMITS;
use placemat_core::board::{
    ArrowEnd, Board, Boxed, Colour, Element, Fill, FillStyle, Font, Head, Heads, Kind, Limit, Path,
    Point, Rng, Size, Stroke, ZKey,
};
use placemat_core::edit::{
    BoxShape, DEFAULT_BOX_SIDE, Edit, EditError, NewElement, NewElementError, NewStyle, ToolKind,
    fit_label, new_element,
};

use crate::create::{apply, empty, feed, left, only, tools, up};
use crate::util::{STUB, board_of, bound, doc, el, free, id, rect};

const RED: Colour = Colour::rgb(0xe0, 0x31, 0x31);

fn make(board: &Board, spec: NewElement) -> Result<Element, NewElementError> {
    new_element(
        board,
        &mut Rng::seeded(7),
        spec,
        &NewStyle::default(),
        &STUB,
    )
}

fn a_box(shape: BoxShape, size: Option<(i32, i32)>, label: Option<&str>) -> NewElement {
    NewElement::Box {
        shape,
        at: Point::new(30, 40),
        size: size.map(|(w, h)| Size::new(w, h)),
        label: label.map(str::to_owned),
    }
}

fn boxed(e: &Element) -> &Boxed {
    let (Kind::Rect(b) | Kind::Ellipse(b) | Kind::Diamond(b)) = &e.kind else {
        panic!("not a box: {:?}", e.kind);
    };
    b
}

/// The limit a refused build names.
fn limit(r: Result<Element, NewElementError>) -> Limit {
    match r {
        Err(NewElementError::Limit(l)) => l.limit,
        other => panic!("not a limit refusal: {other:?}"),
    }
}

/// Two boxes to bind to and a line that cannot be bound to.
fn targets() -> Board {
    let o = Point::new(0, 0);
    let line = Kind::Line(Path::new(o, vec![o, Point::new(1000, 0)]));
    board_of(vec![
        rect("a", "a1", 0, 0),
        rect("b", "a2", 400, 0),
        el("l", "a3", line),
    ])
}

#[test]
fn a_bare_box_is_the_default_square_in_the_default_style() {
    for (shape, want) in [
        (BoxShape::Rect, "rect"),
        (BoxShape::Ellipse, "ellipse"),
        (BoxShape::Diamond, "diamond"),
    ] {
        let e = make(&Board::new(), a_box(shape, None, None)).unwrap();
        let got = match &e.kind {
            Kind::Rect(_) => "rect",
            Kind::Ellipse(_) => "ellipse",
            Kind::Diamond(_) => "diamond",
            Kind::Line(_) | Kind::Arrow(_) | Kind::Text(_) | Kind::Freedraw(_) | _ => {
                panic!("{:?}", e.kind)
            }
        };
        assert_eq!(got, want);
        let b = boxed(&e);
        assert_eq!(b.at, Point::new(30, 40));
        assert_eq!(b.size, Size::new(DEFAULT_BOX_SIDE, DEFAULT_BOX_SIDE));
        assert_eq!((b.fill, b.label.as_deref()), (Fill::None, None));
        assert_eq!(e.stroke, Stroke::default());
        assert_eq!(e.z, ZKey::first());
        assert_eq!(e.id.as_str().len(), 8);
    }
}

#[test]
fn a_labelled_box_without_a_size_fits_its_label() {
    for shape in [BoxShape::Rect, BoxShape::Ellipse, BoxShape::Diamond] {
        let e = make(&Board::new(), a_box(shape, None, Some("abcd"))).unwrap();
        assert_eq!(boxed(&e).size, fit_label(shape, "abcd", &STUB), "{shape:?}");
        assert_ne!(
            boxed(&e).size.h,
            DEFAULT_BOX_SIDE,
            "{shape:?}: fitted, not the default"
        );
        assert_eq!(boxed(&e).label.as_deref(), Some("abcd"));
    }
}

#[test]
fn a_given_size_is_kept_and_a_label_is_normalised_or_dropped() {
    let e = make(
        &Board::new(),
        a_box(BoxShape::Rect, Some((7, 9)), Some("a\r\nb\rc")),
    )
    .unwrap();
    assert_eq!(boxed(&e).size, Size::new(7, 9));
    assert_eq!(boxed(&e).label.as_deref(), Some("a\nb\nc"));
    let blank = make(&Board::new(), a_box(BoxShape::Rect, None, Some(" \n "))).unwrap();
    assert_eq!(boxed(&blank).label, None);
    assert_eq!(
        boxed(&blank).size,
        Size::new(DEFAULT_BOX_SIDE, DEFAULT_BOX_SIDE)
    );
}

#[test]
fn a_text_holds_its_content_in_the_default_font() {
    let text = |content: &str| NewElement::Text {
        at: Point::new(5, 6),
        content: content.to_owned(),
    };
    let e = make(&Board::new(), text("one\r\ntwo")).unwrap();
    let Kind::Text(t) = &e.kind else {
        panic!("{:?}", e.kind);
    };
    assert_eq!((t.at, t.content.as_str()), (Point::new(5, 6), "one\ntwo"));
    assert_eq!(t.font, Font::default());
    for blank in ["", " \n\t"] {
        let got = make(&Board::new(), text(blank));
        assert!(matches!(got, Err(NewElementError::Blank)), "{got:?}");
    }
}

#[test]
fn a_line_runs_from_its_start_in_tenths() {
    let spec = NewElement::Line {
        from: Point::new(10, 20),
        to: Point::new(110, -30),
    };
    let e = make(&Board::new(), spec).unwrap();
    let Kind::Line(p) = &e.kind else {
        panic!("{:?}", e.kind);
    };
    assert_eq!(p.at, Point::new(10, 20));
    assert_eq!(p.points, [Point::new(0, 0), Point::new(1000, -500)]);
}

#[test]
fn an_arrow_keeps_its_ends_and_takes_the_default_heads() {
    let spec = NewElement::Arrow {
        from: bound("a", 10_000, 5_000),
        to: free(700, 50),
        label: Some("calls".to_owned()),
    };
    let e = make(&targets(), spec).unwrap();
    let Kind::Arrow(a) = &e.kind else {
        panic!("{:?}", e.kind);
    };
    assert_eq!(a.from, bound("a", 10_000, 5_000));
    assert_eq!(a.to, free(700, 50));
    assert_eq!(a.heads, Heads::default());
    assert_eq!(a.label.as_deref(), Some("calls"));
    assert_eq!(e.z.as_str(), "a4", "above the board's top key a3");
}

#[test]
fn an_arrow_that_cannot_bind_is_refused() {
    let arrow = |from: ArrowEnd, to: ArrowEnd| NewElement::Arrow {
        from,
        to,
        label: None,
    };
    for (from, to) in [
        (bound("gone", 0, 0), free(9, 9)),
        (free(9, 9), bound("l", 0, 0)),
        (bound("a", 0, 5_000), bound("a", 10_000, 5_000)),
    ] {
        let got = make(&targets(), arrow(from, to));
        assert!(matches!(got, Err(NewElementError::Unbindable)), "{got:?}");
    }
    let both = make(
        &targets(),
        arrow(bound("a", 10_000, 5_000), bound("b", 0, 5_000)),
    );
    assert!(both.is_ok(), "{both:?}");
}

#[test]
fn a_shape_with_no_extent_is_refused() {
    let p = Point::new(3, 3);
    for spec in [
        a_box(BoxShape::Rect, Some((0, 10)), None),
        a_box(BoxShape::Ellipse, Some((10, -4)), Some("x")),
        NewElement::Line { from: p, to: p },
        NewElement::Arrow {
            from: ArrowEnd::Free(p),
            to: ArrowEnd::Free(p),
            label: None,
        },
    ] {
        let got = make(&Board::new(), spec);
        assert!(matches!(got, Err(NewElementError::Empty)), "{got:?}");
    }
}

#[test]
fn values_outside_the_format_are_refused_without_overflow() {
    let far = 1 << 24;
    let line = |from: i32, to: i32| NewElement::Line {
        from: Point::new(from, 0),
        to: Point::new(to, 0),
    };
    let at_edge = NewElement::Box {
        shape: BoxShape::Rect,
        at: Point::new(i32::MAX, 0),
        size: None,
        label: None,
    };
    for spec in [
        at_edge,
        a_box(BoxShape::Rect, Some((i32::MAX, 5)), None),
        line(i32::MIN, i32::MAX),
        // Both ends are in range, but the span is past a path point's range.
        line(-far, far),
        a_box(BoxShape::Rect, None, Some(&"x\n".repeat(16))),
        NewElement::Text {
            at: Point::new(0, 0),
            content: "x".repeat(257),
        },
    ] {
        assert_eq!(limit(make(&Board::new(), spec)), Limit::Range);
    }
}

#[test]
fn a_refusal_leaves_the_rng_where_it_was() {
    let mut rng = Rng::seeded(7);
    let mut twin = rng.clone();
    let top = Kind::Rect(Boxed::new(Point::new(0, 0), Size::new(10, 10)));
    let full = board_of(vec![el("h", &"z".repeat(64), top)]);
    let order = new_element(
        &full,
        &mut rng,
        a_box(BoxShape::Rect, None, None),
        &NewStyle::default(),
        &STUB,
    );
    assert_eq!(limit(order), Limit::Order);
    let refused = [
        NewElement::Text {
            at: Point::new(0, 0),
            content: String::new(),
        },
        NewElement::Arrow {
            from: bound("gone", 0, 0),
            to: free(9, 9),
            label: None,
        },
        a_box(BoxShape::Rect, Some((i32::MAX, 5)), None),
    ];
    for spec in refused {
        assert!(new_element(&Board::new(), &mut rng, spec, &NewStyle::default(), &STUB).is_err());
    }
    assert_eq!(rng.seed(), twin.seed());
}

#[test]
fn the_style_reaches_every_kind_that_takes_it() {
    let mut style = NewStyle::default();
    assert_eq!(style.fill, Fill::None, "the default style is unfilled");
    style.stroke.colour = RED;
    style.stroke.width = 40;
    style.fill = Fill::Colour {
        colour: RED,
        style: FillStyle::Solid,
    };
    style.heads.start = Head::Dot;
    style.heads.end = Head::Bar;
    let build =
        |spec| new_element(&Board::new(), &mut Rng::seeded(7), spec, &style, &STUB).unwrap();
    let b = build(a_box(BoxShape::Diamond, None, None));
    assert_eq!((b.stroke, boxed(&b).fill), (style.stroke, style.fill));
    let t = build(NewElement::Text {
        at: Point::new(0, 0),
        content: "x".to_owned(),
    });
    assert_eq!(t.stroke, style.stroke);
    let l = build(NewElement::Line {
        from: Point::new(0, 0),
        to: Point::new(5, 5),
    });
    assert_eq!(l.stroke, style.stroke);
    let a = build(NewElement::Arrow {
        from: free(0, 0),
        to: free(5, 5),
        label: None,
    });
    let Kind::Arrow(arrow) = &a.kind else {
        panic!("{:?}", a.kind);
    };
    assert_eq!((a.stroke, arrow.heads), (style.stroke, style.heads));
}

#[test]
fn built_elements_insert_one_above_the_other() {
    let mut d = doc(&Board::new());
    let mut rng = Rng::seeded(7);
    let style = NewStyle::default();
    let mut ids = Vec::new();
    for _ in 0..2 {
        let spec = a_box(BoxShape::Rect, None, Some("abcd"));
        let e = new_element(d.board(), &mut rng, spec, &style, &STUB).unwrap();
        ids.push((e.id.clone(), e.z.as_str().to_owned()));
        assert!(d.apply(Edit::Insert { elements: vec![e] }, &STUB).unwrap());
    }
    assert_ne!(ids[0].0, ids[1].0);
    assert_eq!((ids[0].1.as_str(), ids[1].1.as_str()), ("a1", "a2"));
    assert_eq!(d.board().len(), 2);
    assert!(d.board().get(&id("gone")).is_none());
}

#[test]
fn a_clicked_box_is_the_element_the_helper_builds() {
    // A click centres the default square on the press; both draw from the same seeded rng.
    let (mut t, mut d) = (tools(), empty());
    let picked = t.set(ToolKind::Rect, &d);
    apply(&mut d, &picked);
    feed(&mut t, &mut d, left(300.0, 200.0), 1.0);
    feed(&mut t, &mut d, up(300.0, 200.0), 1.0);
    let half = DEFAULT_BOX_SIDE / 2;
    let spec = NewElement::Box {
        shape: BoxShape::Rect,
        at: Point::new(300 - half, 200 - half),
        size: Some(Size::new(DEFAULT_BOX_SIDE, DEFAULT_BOX_SIDE)),
        label: None,
    };
    assert_eq!(only(&d), make(&Board::new(), spec).unwrap());
}

#[test]
fn a_full_board_still_builds_and_the_insert_is_what_refuses() {
    let full = board_of(
        (0..LIMITS.elements)
            .map(|i| rect(&format!("r{i}"), "a1", 0, 0))
            .collect(),
    );
    let mut rng = Rng::seeded(7);
    let mut twin = rng.clone();
    let spec = a_box(BoxShape::Rect, None, None);
    let e = new_element(&full, &mut rng, spec, &NewStyle::default(), &STUB).unwrap();
    assert_ne!(rng.seed(), twin.seed(), "the build moved the rng");
    let mut d = doc(&full);
    let err = d
        .apply(Edit::Insert { elements: vec![e] }, &STUB)
        .unwrap_err();
    assert!(
        matches!(&err, EditError::Limit(r) if r.limit == Limit::Elements),
        "{err:?}"
    );
    assert_eq!(d.board().len(), LIMITS.elements, "nothing landed");
}

#[test]
fn two_builds_against_the_same_board_share_a_paint_key() {
    let board = targets();
    let mut rng = Rng::seeded(7);
    let style = NewStyle::default();
    let mut build = || {
        let spec = a_box(BoxShape::Rect, None, None);
        new_element(&board, &mut rng, spec, &style, &STUB).unwrap()
    };
    let (one, two) = (build(), build());
    assert_ne!(one.id, two.id);
    assert_eq!(one.z, two.z, "the first was never applied");
    assert_eq!(one.z.as_str(), "a4");
}

#[test]
fn hidden_characters_and_outer_spaces_are_kept_as_given() {
    // U+202E, the right-to-left override, flips how the text after it reads.
    let given = " a\u{202e}b ";
    let e = make(&Board::new(), a_box(BoxShape::Rect, None, Some(given))).unwrap();
    assert_eq!(boxed(&e).label.as_deref(), Some(given));
    let spec = NewElement::Text {
        at: Point::new(0, 0),
        content: given.to_owned(),
    };
    let t = make(&Board::new(), spec).unwrap();
    assert!(
        matches!(&t.kind, Kind::Text(x) if x.content == given),
        "{:?}",
        t.kind
    );
    let spec = NewElement::Arrow {
        from: free(0, 0),
        to: free(5, 5),
        label: Some(given.to_owned()),
    };
    let a = make(&Board::new(), spec).unwrap();
    assert!(
        matches!(&a.kind, Kind::Arrow(x) if x.label.as_deref() == Some(given)),
        "{:?}",
        a.kind
    );
}
