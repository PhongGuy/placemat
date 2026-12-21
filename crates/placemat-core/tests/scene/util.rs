//! Builders shared by the scene tests.

use placemat_core::board::{
    Anchor, Arrow, ArrowEnd, Board, Boxed, Colour, Dash, Element, ElementId, Fill, FillStyle, Kind,
    Point, Seed, Size, Text, ZKey,
};
use placemat_core::scene::{FixedAdvance, Geometry, Rect, Scene};
use std::path::Path;

pub const STUB: FixedAdvance = FixedAdvance::new(0.5, 1.25);

pub type Row = (String, u32, Rect, (f64, f64), Geometry);

pub fn everything() -> Rect {
    Rect::new(-1e12, -1e12, 1e12, 1e12)
}

pub fn id(s: &str) -> ElementId {
    ElementId::new(s).unwrap()
}

pub fn z(s: &str) -> ZKey {
    ZKey::new(s).unwrap()
}

pub fn rect(i: &str, z_key: &str, x: i32, y: i32) -> Element {
    let body = Boxed::new(Point::new(x, y), Size::new(200, 100));
    Element::new(id(i), Seed::new(1).unwrap(), z(z_key), Kind::Rect(body))
}

/// A box of `shape` (0 rect, 1 ellipse, 2 diamond) at `at` sized `size`, filled light blue in
/// `fill` when given, with stroke `(width tenths, roughness tenths, dash)`; id `s`, z `a1`.
pub fn shaped(
    shape: u8,
    at: (i32, i32),
    size: (i32, i32),
    fill: Option<FillStyle>,
    stroke: (u16, u16, Dash),
    seed: u32,
) -> Element {
    let mut body = Boxed::new(Point::new(at.0, at.1), Size::new(size.0, size.1));
    if let Some(style) = fill {
        body.fill = Fill::Colour {
            colour: Colour::rgb(0xa5, 0xd8, 0xff),
            style,
        };
    }
    let kind = match shape {
        0 => Kind::Rect(body),
        1 => Kind::Ellipse(body),
        _ => Kind::Diamond(body),
    };
    let mut e = Element::new(id("s"), Seed::new(seed).unwrap(), z("a1"), kind);
    (e.stroke.width, e.stroke.roughness, e.stroke.dash) = stroke;
    e
}

pub fn arrow(i: &str, z_key: &str, from: &str, to: &str) -> Element {
    let end = |t: &str, x| ArrowEnd::Bound {
        target: id(t),
        anchor: Anchor::new(x, 5_000),
    };
    let a = Arrow::new(end(from, 10_000), end(to, 0));
    Element::new(id(i), Seed::new(2).unwrap(), z(z_key), Kind::Arrow(a))
}

pub fn rows(scene: &Scene, view: Rect) -> Vec<Row> {
    scene
        .visible(view)
        .map(|v| {
            (
                v.id.to_string(),
                v.rank,
                v.bounds,
                v.origin,
                v.geometry.clone(),
            )
        })
        .collect()
}

/// A small board of every kind near the origin, whose arrows bind to any earlier id or themselves.
pub fn small_board(r: &mut fastrand::Rng) -> Board {
    let mut b = Board::new();
    for i in 0..r.usize(4..30) {
        let name = format!("e{i}");
        let (x, y) = (r.i32(-2000..=2000), r.i32(-2000..=2000));
        let kind = match r.u8(..4) {
            0 => Kind::Ellipse(Boxed::new(
                Point::new(x, y),
                Size::new(r.i32(-300..=300), 80),
            )),
            1 => Kind::Text(Text::new(Point::new(x, y), format!("t{i}\nline"))),
            2 => {
                let mut end = || {
                    if r.bool() {
                        let target = id(&format!("e{}", r.usize(..=i)));
                        ArrowEnd::Bound {
                            target,
                            anchor: Anchor::new(r.u16(..=10_000), 0),
                        }
                    } else {
                        ArrowEnd::Free(Point::new(r.i32(-2000..=2000), 0))
                    }
                };
                Kind::Arrow(Arrow::new(end(), end()))
            }
            _ => Kind::Rect(Boxed::new(
                Point::new(x, y),
                Size::new(120, r.i32(-90..=90)),
            )),
        };
        let e = Element::new(
            id(&name),
            Seed::new(r.u32(..=Seed::MAX)).unwrap(),
            z(["a1", "a2", "a3"][r.usize(..3)]),
            kind,
        );
        b.insert(e).unwrap();
    }
    b
}

/// Whether this run rewrites the committed fixtures, given `PLACEMAT_BLESS` and `CI`. Err when a
/// bless is asked for under CI, where it would hide drift by rewriting the file it compares against.
pub fn bless(flag: Option<&str>, ci: Option<&str>) -> Result<bool, String> {
    let wanted = flag == Some("1");
    if wanted && ci.is_some() {
        return Err(
            "PLACEMAT_BLESS=1 is refused under CI: bless locally and commit the result".into(),
        );
    }
    Ok(wanted)
}

/// Rewrites `path` with `now` when blessing, then panics with `drift` unless the committed file
/// equals `now`. Returns the committed text.
pub fn bless_or_compare(path: &Path, now: &str, drift: &str) -> String {
    let flag = std::env::var("PLACEMAT_BLESS").ok();
    // Presence alone marks CI, so a non-UTF-8 value still counts as set.
    let ci = std::env::var_os("CI");
    let ci = ci.as_ref().map(|v| v.to_str().unwrap_or(""));
    if bless(flag.as_deref(), ci).unwrap_or_else(|e| panic!("{e}")) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, now).unwrap();
    }
    let committed = std::fs::read_to_string(path).unwrap_or_else(|e| {
        panic!(
            "{}: {e}; bless it once with PLACEMAT_BLESS=1",
            path.display()
        )
    });
    if let Some(at) = first_drift(&committed, now) {
        panic!("{}: {drift}; {at}", path.display());
    }
    committed
}

/// The first line where `now` departs from `committed`, with its number and both texts, or None
/// when they are equal.
pub fn first_drift(committed: &str, now: &str) -> Option<String> {
    if committed == now {
        return None;
    }
    let (mut old, mut new) = (committed.lines(), now.lines());
    let shown = |l: Option<&str>| l.map_or("<end of file>".to_owned(), |l| format!("{l:?}"));
    for n in 1.. {
        let (o, w) = (old.next(), new.next());
        // Same lines throughout: either one side lacks the last newline or the endings differ.
        if o.is_none() && w.is_none() {
            let why = if committed.ends_with('\n') == now.ends_with('\n') {
                "only the line endings differ"
            } else {
                "only the final newline differs"
            };
            return Some(why.into());
        }
        if o != w {
            return Some(format!(
                "first difference at line {n}: expected {}, actual {}",
                shown(o),
                shown(w)
            ));
        }
    }
    None
}

#[test]
fn bless_follows_the_flag_and_refuses_under_ci() {
    assert_eq!(bless(None, None), Ok(false));
    assert_eq!(bless(Some("1"), None), Ok(true));
    assert_eq!(bless(Some("0"), None), Ok(false));
    assert_eq!(bless(None, Some("true")), Ok(false));
    let err = bless(Some("1"), Some("true")).unwrap_err();
    assert!(
        err.contains("CI") && err.contains("PLACEMAT_BLESS"),
        "{err}"
    );
    assert!(
        bless(Some("1"), Some("")).is_err(),
        "an empty CI still counts as CI"
    );
}

#[test]
fn drift_names_the_first_differing_line() {
    assert_eq!(first_drift("a\nb\nc\n", "a\nb\nc\n"), None);
    let d = first_drift("a\nb\nc\n", "a\nB\nc\n").unwrap();
    assert!(
        d.contains("line 2") && d.contains("\"b\"") && d.contains("\"B\""),
        "{d}"
    );
    let short = first_drift("a\nb\n", "a\n").unwrap();
    assert!(
        short.contains("line 2") && short.contains("<end of file>"),
        "{short}"
    );
    assert_eq!(
        first_drift("a\r\n", "a\n").as_deref(),
        Some("only the line endings differ")
    );
    for (committed, now) in [("a\n", "a"), ("a", "a\n")] {
        assert_eq!(
            first_drift(committed, now).as_deref(),
            Some("only the final newline differs"),
            "{committed:?} vs {now:?}"
        );
    }
}
