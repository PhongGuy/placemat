//! Builders shared by the board tests.

use placemat_core::board::{
    Align, Anchor, Arrow, ArrowEnd, Board, Boxed, Colour, Dash, Element, ElementId, Fill,
    FillStyle, FontFamily, Head, Kind, LIMITS, LimitReached, Path, Point, Seed, Size, Text,
    VERSION, ZKey, load,
};

pub fn id(s: &str) -> ElementId {
    ElementId::new(s).unwrap()
}

pub fn z(s: &str) -> ZKey {
    ZKey::new(s).unwrap()
}

pub fn seed(n: u32) -> Seed {
    Seed::new(n).unwrap()
}

pub fn el(i: &str, s: u32, k: &str, kind: Kind) -> Element {
    Element::new(id(i), seed(s), z(k), kind)
}

pub fn rect(i: &str, x: i32, y: i32) -> Element {
    el(
        i,
        1,
        "a1",
        Kind::Rect(Boxed::new(Point::new(x, y), Size::new(200, 100))),
    )
}

pub fn labelled(i: &str, label: String) -> Element {
    let mut boxed = Boxed::new(Point::new(0, 0), Size::new(1, 1));
    boxed.label = Some(label);
    el(i, 1, "a1", Kind::Rect(boxed))
}

/// `LimitReached` is non-exhaustive, so tests compare the limit's name.
pub fn limit(r: Result<(), LimitReached>) -> Result<(), &'static str> {
    r.map_err(|e| e.limit.as_str())
}

/// `text` with its header moved one version past this build, so it loads read-only.
pub fn newer_board(text: &str) -> String {
    let now = format!("placemat-board version={VERSION}");
    assert!(
        text.starts_with(&now),
        "not a board at VERSION: {:?}",
        text.lines().next()
    );
    text.replacen(&now, &format!("placemat-board version={}", VERSION + 1), 1)
}

/// Every kind in canonical form; `all_kinds_board` is its model.
pub const ALL_KINDS: &str = r##"placemat-board version=1

rect "3kTq8wZp" {
    at 80 120
    seed 1640275519
    size 200 100
    fill "#a5d8ff" style=hachure
    stroke "#1e1e1e" width=2 roughness=1 dash=solid
    label "Web client"
    z "a1"
}

rect "7hWc4nRd" {
    at 480 120
    seed 288140027
    size 200 100
    fill "#b2f2bb" style=cross-hatch
    stroke "#1e1e1e" width=2.5 roughness=0 dash=dashed
    z "a2"
}

arrow "9rLm2xQe" {
    from "3kTq8wZp" x=1 y=0.5
    seed 905113748
    to "7hWc4nRd" x=0 y=0.5
    head start=none end=arrow
    stroke "#1e1e1e" width=2 roughness=1 dash=solid
    label "HTTPS"
    z "a3"
}

arrow "aFree001" {
    from 120 340
    seed 7
    to -40 -7
    head start=bar end=triangle
    stroke "#1e1e1e" width=2 roughness=1 dash=solid
    z "a4"
}

ellipse "b2Dy6sKu" {
    at 500 320
    seed 1197760311
    size 160 90
    fill "#ffec99" style=zigzag
    stroke "#1e1e1e" width=2 roughness=1 dash=solid
    label "Postgres"
    z "a6"
}

diamond "d1Mn5pQr" {
    at -10 0
    seed 0
    size 0 0
    fill "#ffec99ff" style=solid
    stroke "#868e96" width=0.5 roughness=10 dash=dotted
    label ""
    z "a5"
}

line "e5Gp0vXa" {
    at 580 220
    seed 2034019962
    points 0 0 0 100 -0.5 1.5
    stroke "#868e96" width=1 roughness=1 dash=dashed
    z "a7"
}

freedraw "f7Hj2kLm" {
    at 0 0
    seed 2147483647
    points 0.1 0.2 16777216 -16777216
    stroke "#1e1e1e" width=2 roughness=1 dash=solid
    z "a8"
}

text "q1Nf3jTb" {
    at 80 260
    seed 51807420
    content "Sketch of the v1 request path.\nNot to scale."
    font family=normal size=20.5 align=center
    stroke "#1e1e1e" width=2 roughness=1 dash=solid
    z "a9"
}

text "q2Code00" {
    at -1 -1
    seed 1
    content "fn main() {}"
    font family=code size=12 align=right
    stroke "#1e1e1e" width=2 roughness=1 dash=solid
    z "aA"
}
"##;

pub fn all_kinds_board() -> Board {
    let grey = Colour::rgb(0x86, 0x8e, 0x96);
    let mut web = Boxed::new(Point::new(80, 120), Size::new(200, 100));
    web.fill = Fill::Colour {
        colour: Colour::rgb(0xa5, 0xd8, 0xff),
        style: FillStyle::Hachure,
    };
    web.label = Some("Web client".to_owned());
    let mut api = Boxed::new(Point::new(480, 120), Size::new(200, 100));
    api.fill = Fill::Colour {
        colour: Colour::rgb(0xb2, 0xf2, 0xbb),
        style: FillStyle::CrossHatch,
    };
    let mut api = el("7hWc4nRd", 288_140_027, "a2", Kind::Rect(api));
    (api.stroke.width, api.stroke.roughness, api.stroke.dash) = (25, 0, Dash::Dashed);
    let mut http = Arrow::new(
        ArrowEnd::Bound {
            target: id("3kTq8wZp"),
            anchor: Anchor::new(10_000, 5_000),
        },
        ArrowEnd::Bound {
            target: id("7hWc4nRd"),
            anchor: Anchor::new(0, 5_000),
        },
    );
    http.label = Some("HTTPS".to_owned());
    let mut free = Arrow::new(
        ArrowEnd::Free(Point::new(120, 340)),
        ArrowEnd::Free(Point::new(-40, -7)),
    );
    (free.heads.start, free.heads.end) = (Head::Bar, Head::Triangle);
    let mut db = Boxed::new(Point::new(500, 320), Size::new(160, 90));
    db.fill = Fill::Colour {
        colour: Colour::rgb(0xff, 0xec, 0x99),
        style: FillStyle::Zigzag,
    };
    db.label = Some("Postgres".to_owned());
    let mut gem = Boxed::new(Point::new(-10, 0), Size::new(0, 0));
    gem.fill = Fill::Colour {
        colour: Colour::rgba(0xff, 0xec, 0x99, 0xff),
        style: FillStyle::Solid,
    };
    gem.label = Some(String::new());
    let mut gem = el("d1Mn5pQr", 0, "a5", Kind::Diamond(gem));
    gem.stroke.colour = grey;
    (gem.stroke.width, gem.stroke.roughness, gem.stroke.dash) = (5, 100, Dash::Dotted);
    let line = Path::new(
        Point::new(580, 220),
        vec![Point::new(0, 0), Point::new(0, 1000), Point::new(-5, 15)],
    );
    let mut line = el("e5Gp0vXa", 2_034_019_962, "a7", Kind::Line(line));
    line.stroke.colour = grey;
    (line.stroke.width, line.stroke.dash) = (10, Dash::Dashed);
    let pen = Path::new(
        Point::new(0, 0),
        vec![Point::new(1, 2), Point::new(167_772_160, -167_772_160)],
    );
    let mut note = Text::new(
        Point::new(80, 260),
        "Sketch of the v1 request path.\nNot to scale.".to_owned(),
    );
    (note.font.family, note.font.size, note.font.align) = (FontFamily::Normal, 205, Align::Center);
    let mut code = Text::new(Point::new(-1, -1), "fn main() {}".to_owned());
    (code.font.family, code.font.size, code.font.align) = (FontFamily::Code, 120, Align::Right);
    let mut b = Board::new();
    for e in [
        el("3kTq8wZp", 1_640_275_519, "a1", Kind::Rect(web)),
        api,
        el("9rLm2xQe", 905_113_748, "a3", Kind::Arrow(http)),
        el("aFree001", 7, "a4", Kind::Arrow(free)),
        el("b2Dy6sKu", 1_197_760_311, "a6", Kind::Ellipse(db)),
        gem,
        line,
        el("f7Hj2kLm", Seed::MAX, "a8", Kind::Freedraw(pen)),
        el("q1Nf3jTb", 51_807_420, "a9", Kind::Text(note)),
        el("q2Code00", 1, "aA", Kind::Text(code)),
    ] {
        b.insert(e).unwrap();
    }
    b
}

/// Every fixture under `tests/fixtures/boards/canonical/`, sorted; the board and scene suites
/// both walk this one list, and each checks it against the directory.
pub const CANONICAL: [&str; 12] = [
    "arrow", "diamond", "ellipse", "empty", "escapes", "freedraw", "heads", "line", "pen", "rect",
    "text", "unknown",
];

/// A fixture under `tests/fixtures/boards/`, read as text.
pub fn fixture(rel: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/boards")
        .join(rel);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn widest(e: &mut Element) {
    e.stroke.colour = Colour::rgba(0xff, 0xff, 0xff, 0xff);
    (e.stroke.width, e.stroke.roughness, e.stroke.dash) = (999, 99, Dash::Dashed);
}

/// A board filled to every limit: the unknown-bytes, point, element and string budgets.
pub fn limits_board() -> Board {
    let blob = "a".repeat(LIMITS.unknown_bytes_total - 64);
    let start = format!("placemat-board version=1\n\nwidget \"w\" blob=\"{blob}\"\n");
    let mut b = load(start.as_bytes()).unwrap().board;
    let wid = |i: usize| id(&format!("{i:0>32}"));
    let zmax = z(&"z".repeat(64));
    let t = 167_772_159;
    let pens = LIMITS.points_total / LIMITS.points_per_element;
    for i in 0..pens {
        let path = Path::new(
            Point::new(-(1 << 24), -(1 << 24)),
            vec![Point::new(-t, -t); LIMITS.points_per_element],
        );
        let mut e = Element::new(wid(i), seed(Seed::MAX), zmax.clone(), Kind::Freedraw(path));
        widest(&mut e);
        b.insert(e).unwrap();
    }
    let per_label = LIMITS.string_bytes_total / (LIMITS.elements - pens);
    for i in pens..LIMITS.elements {
        let end = |n: usize| ArrowEnd::Bound {
            target: wid(n),
            anchor: Anchor::new(1234, 5678),
        };
        let mut a = Arrow::new(end(i % pens), end((i + 1) % pens));
        (a.heads.start, a.heads.end) = (Head::Triangle, Head::Triangle);
        a.label = Some("a".repeat(per_label));
        let mut e = Element::new(wid(i), seed(Seed::MAX), zmax.clone(), Kind::Arrow(a));
        widest(&mut e);
        b.insert(e).unwrap();
    }
    b
}

/// Boxes stacked at one spot, each as large as a box may be, hachured and dashed: the most
/// path work a board within the limits can put under one pixel.
pub fn stacked_hachure_board() -> Board {
    stacked_hachure_boxes(1 << 24)
}

/// `STACKED_BOXES` hachured, dashed boxes `side` units square, stacked centred on the origin.
pub fn stacked_hachure_boxes(side: i32) -> Board {
    let mut b = Board::new();
    for i in 0..STACKED_BOXES {
        b.insert(hachured(&format!("s{i:04}"), 1 + i as u32, side))
            .unwrap();
    }
    b
}

/// One hachured, dashed box `side` units square, centred on the origin.
pub fn hachured_box(side: i32) -> Board {
    let mut b = Board::new();
    b.insert(hachured("box", 1, side)).unwrap();
    b
}

/// A hachured, dashed rect `side` units square, centred on the origin.
fn hachured(i: &str, s: u32, side: i32) -> Element {
    let mut body = Boxed::new(Point::new(-side / 2, -side / 2), Size::new(side, side));
    body.fill = Fill::Colour {
        colour: Colour::rgb(0xa5, 0xd8, 0xff),
        style: FillStyle::Hachure,
    };
    let mut e = el(i, s, "a1", Kind::Rect(body));
    e.stroke.dash = Dash::Dashed;
    e
}

/// How many boxes `stacked_hachure_board` stacks.
pub const STACKED_BOXES: usize = 100;

/// Every kind at the edge of its range: boxes reaching 2^25, every fill, 10,000-point paths
/// at the point limit, a 20-line text at size 100, and arrows between the far corners.
pub fn extremes_board() -> Board {
    const M: i32 = 1 << 24;
    let t = 10 * M;
    let fills = [
        None,
        Some(FillStyle::Hachure),
        Some(FillStyle::CrossHatch),
        Some(FillStyle::Solid),
        Some(FillStyle::Zigzag),
    ];
    let spans = [
        ((M, M), (M, M)),
        ((-M, -M), (-M, -M)),
        ((-M, -M), (M, M)),
        ((M, M), (-M, -M)),
        ((0, 0), (M, 1)),
        ((0, 0), (M, 0)),
        ((M, -M), (0, 0)),
    ];
    let mut kinds = Vec::new();
    for (at, size) in spans {
        for fill in fills {
            let mut body = Boxed::new(Point::new(at.0, at.1), Size::new(size.0, size.1));
            if let Some(style) = fill {
                body.fill = Fill::Colour {
                    colour: Colour::rgb(1, 2, 3),
                    style,
                };
            }
            body.label = Some("w".repeat(300));
            kinds.extend([
                Kind::Rect(body.clone()),
                Kind::Ellipse(body.clone()),
                Kind::Diamond(body),
            ]);
        }
    }
    let zigzag: Vec<Point> = (0..10_000)
        .map(|i| {
            if i % 2 == 0 {
                Point::new(-t, t)
            } else {
                Point::new(t, -t)
            }
        })
        .collect();
    kinds.push(Kind::Line(Path::new(Point::new(M, -M), zigzag.clone())));
    kinds.push(Kind::Freedraw(Path::new(Point::new(-M, M), zigzag)));
    let mut text = Text::new(Point::new(M, M), vec!["é".repeat(300); 20].join("\n"));
    text.font.size = 1000;
    kinds.push(Kind::Text(text));
    let mut free = Arrow::new(
        ArrowEnd::Free(Point::new(-M, -M)),
        ArrowEnd::Free(Point::new(M, M)),
    );
    (free.heads.start, free.heads.end) = (Head::Triangle, Head::Dot);
    free.label = Some("w".repeat(300));
    kinds.push(Kind::Arrow(free));
    // x0 is the box at (M, M) sized (M, M); x15 the one at (-M, -M) sized (-M, -M).
    let far = |target: &str| ArrowEnd::Bound {
        target: id(target),
        anchor: Anchor::new(10_000, 10_000),
    };
    kinds.push(Kind::Arrow(Arrow::new(far("x0"), far("x15"))));
    let mut b = Board::new();
    for (i, kind) in kinds.into_iter().enumerate() {
        let mut e = Element::new(
            id(&format!("x{i}")),
            Seed::new(Seed::MAX).unwrap(),
            z("a1"),
            kind,
        );
        (e.stroke.width, e.stroke.roughness, e.stroke.dash) = (1000, 100, Dash::Dotted);
        b.insert(e).unwrap();
    }
    b
}

/// `count` cross-hatched boxes `side` units square, stroke 1, stacked at the origin: at 4,000
/// units each fill is 5,644 subpaths.
pub fn cross_hatched_boxes(count: usize, side: i32) -> Board {
    let mut b = Board::new();
    for i in 0..count {
        let mut e = hachured(&format!("c{i:05}"), 1 + i as u32, side);
        if let Kind::Rect(body) = &mut e.kind {
            body.fill = Fill::Colour {
                colour: Colour::rgb(0xa5, 0xd8, 0xff),
                style: FillStyle::CrossHatch,
            };
        }
        (e.stroke.width, e.stroke.dash) = (10, Dash::Solid);
        b.insert(e).unwrap();
    }
    b
}

/// The box of `cross_hatched_boxes` drawn with `seed`, alone.
pub fn cross_hatched_box(seed: u32) -> Board {
    let stack = cross_hatched_boxes(seed as usize, 4000);
    let mut b = Board::new();
    b.insert(stack.elements().last().unwrap().clone()).unwrap();
    b
}

/// One 4,000-unit cross-hatched box over a small rect above it, which makes the board taller:
/// five wheel notches in from its fit in a 1280 x 766 canvas is zoom 0.2558.
pub fn cross_hatched_box_with_a_mark() -> Board {
    let mut b = cross_hatched_box(1);
    let mark = Boxed::new(Point::new(-2000, -2415), Size::new(10, 10));
    b.insert(el("a", 1, "a1", Kind::Rect(mark))).unwrap();
    b
}

/// One frame the GPU burst times, at scale 2.
pub struct TimedFrame {
    pub name: &'static str,
    pub board: Board,
    /// The canvas's width.
    pub width: i32,
    /// The canvas height, and the wheel notches in at its middle from the board's fit.
    pub canvas: i32,
    pub notches: i32,
    /// Whether to drag on from there to the dearest view that paints the box whole.
    pub far: bool,
    /// Whether to zoom in at the box's top left corner instead, and drag that to the middle.
    pub rim: bool,
    /// The zoom, and the canvas middle's way from the board's in canvases, for a frame that no
    /// whole number of notches reaches.
    pub view: Option<(f64, (f64, f64))>,
}

/// Squares strewn over an area, `over` of them on top of the box and `under` beneath it.
#[derive(Clone, Copy)]
struct Strewn {
    side: i32,
    style: FillStyle,
    /// The stroke's width in tenths.
    width: u16,
    over: u32,
    under: u32,
    /// The left, top, width and height they lie within.
    area: [i32; 4],
}

impl Strewn {
    fn elements(self) -> impl Iterator<Item = Element> {
        let [left, top, width, height] = self.area;
        (0..self.over + self.under).map(move |i| {
            let along = |from: i32, length: i32, step: f64| {
                from + ((f64::from(i) * step).fract() * f64::from(length - self.side)) as i32
            };
            let at = Point::new(along(left, width, 0.618_034), along(top, height, 0.754_877));
            let mut body = Boxed::new(at, Size::new(self.side, self.side));
            body.fill = Fill::Colour {
                colour: Colour::rgb(0xff, 0xc9, 0xc9),
                style: self.style,
            };
            // Equal z keys paint in id order, and the box is a "c".
            let layer = if i < self.over { "t" } else { "a" };
            let mut e = el(&format!("{layer}{i:05}"), 1, "a1", Kind::Rect(body));
            (e.stroke.width, e.stroke.dash) = (self.width, Dash::Solid);
            e
        })
    }
}

/// An outlined square with a stroke of width 1.
fn outlined(i: &str, at: (i32, i32), side: i32) -> Element {
    let body = Boxed::new(Point::new(at.0, at.1), Size::new(side, side));
    let mut e = el(i, 1, "a1", Kind::Rect(body));
    (e.stroke.width, e.stroke.dash) = (10, Dash::Solid);
    e
}

fn joined(mut b: Board, elements: impl IntoIterator<Item = Element>) -> Board {
    for e in elements {
        b.insert(e).unwrap();
    }
    b
}

/// The 4,000-unit cross-hatched box alone, under one small outline, and among squares that spend
/// much of the shade pool; and the last of those squares without the box.
pub fn timed_frames() -> Vec<TimedFrame> {
    let (lone, marked) = (cross_hatched_box(1), cross_hatched_box_with_a_mark());
    let under = |b: &Board, x, y| joined(b.clone(), [outlined("t", (x - 100, y - 100), 200)]);
    let (top, far_top) = (under(&lone, 0, 0), under(&marked, 450, 1557));
    let crossed = |side, over, under, area| Strewn {
        side,
        style: FillStyle::CrossHatch,
        width: 10,
        over,
        under,
        area,
    };
    let near = crossed(200, 5, 19, [-1800, -1200, 3600, 2400]);
    let far = crossed(400, 3, 3, [-1900, 150, 3800, 1750]);
    let tall = Strewn {
        style: FillStyle::Solid,
        width: 40,
        ..crossed(300, 270, 270, [-1700, -1050, 3400, 2100])
    };
    // Marks in the box's corners keep the fit it gives the board.
    let corners = [(-2000, -2000), (1990, -2000), (-2000, 1990), (1990, 1990)];
    let marks = corners.iter().enumerate();
    let marks = marks.map(|(i, at)| outlined(&format!("m{i}"), *at, 10));
    let frame = |name, board: &Board, canvas, notches, far| TimedFrame {
        name,
        board: board.clone(),
        width: 1280,
        canvas,
        notches,
        far,
        rim: false,
        view: None,
    };
    // In large windows: `back` are cuts that only their closer price lets the free slot hatch, and
    // `master` the dearest frames there were without it.
    let back = |name, board: &Board, zoom, pan| TimedFrame {
        width: 2560,
        view: Some((zoom, pan)),
        ..frame(name, board, 1406, 0, false)
    };
    let huge = cross_hatched_boxes(1, 8000);
    // `share` hatch a second box beside the one the slot pays for, near the most line and memory the
    // two may take. Another seed for the upper box draws other lines and may lose it its hatching.
    let two = |lower, upper: i32, (x, y): (i32, i32)| {
        let mut e = cross_hatched_boxes(8, upper)
            .elements()
            .last()
            .unwrap()
            .clone();
        if let Kind::Rect(body) = &mut e.kind {
            body.at = Point::new(x - upper / 2, y - upper / 2);
        }
        joined(cross_hatched_boxes(1, lower), [e])
    };
    let concentric = two(8000, 4000, (0, 0));
    let rim = |name, board: &Board, notches| TimedFrame {
        rim: true,
        ..frame(name, board, 766, notches, false)
    };
    // What shows at the corner is a few hundred units wide, then a hundred and fifty.
    let corner = |side: i32| {
        let at = -2000 - side / 2;
        joined(lone.clone(), [outlined("t", (at, at), side)])
    };
    let wide = crossed(24, 130, 130, [-2180, -2110, 360, 220]);
    let close = crossed(20, 51, 51, [-2070, -2040, 140, 80]);
    let among = |b: &Board, s: Strewn| joined(b.clone(), s.elements());
    vec![
        frame("lone-4", &lone, 766, 4, false),
        frame("lone-5", &lone, 766, 5, false),
        frame("lone-8", &lone, 766, 8, false),
        frame("lone-far", &marked, 766, 5, true),
        frame("lone-tall-7", &lone, 800, 7, false),
        frame("lone-tall-12", &lone, 800, 12, false),
        frame("top-4", &top, 766, 4, false),
        frame("top-5", &top, 766, 5, false),
        frame("top-8", &top, 766, 8, false),
        frame("top-far", &far_top, 766, 5, true),
        frame("top-tall-7", &top, 800, 7, false),
        frame("pool-5", &among(&lone, near), 766, 5, false),
        frame("pool-far", &among(&marked, far), 766, 5, true),
        frame("pool-tall-7", &among(&lone, tall), 800, 7, false),
        frame(
            "squares-tall-7",
            &among(&joined(Board::new(), marks), tall),
            800,
            7,
            false,
        ),
        rim("lone-rim-30", &lone, 30),
        rim("lone-rim-40", &lone, 40),
        rim("top-rim-30", &corner(20), 30),
        rim("top-rim-40", &corner(8), 40),
        rim("pool-rim-30", &among(&lone, wide), 30),
        rim("pool-rim-40", &among(&lone, close), 40),
        back("back-4000", &lone, 0.41, (0.0, 0.0)),
        back("back-8000", &huge, 0.615, (0.0, 0.0)),
        TimedFrame {
            width: 1920,
            canvas: 1046,
            ..back("back-8000w", &huge, 0.343, (0.0, 0.0))
        },
        back("share-8000", &concentric, 1.17371, (0.5, 0.5)),
        back(
            "share-4000",
            &two(4000, 2500, (900, 500)),
            1.17371,
            // A quarter canvas from the lower box's middle, which is not the board's.
            (0.2156, 0.1),
        ),
        TimedFrame {
            width: 1920,
            canvas: 1046,
            ..back("share-8000w", &concentric, 0.58715, (-0.4, 0.3))
        },
        back("master-4000", &lone, 0.35974, (0.0, 0.0)),
        back("master-8000", &huge, 0.65354, (0.0, 0.0)),
    ]
}
