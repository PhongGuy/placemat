//! Boards at the limits that export the most, each within a 4000-unit square (under 64 Mpx at 2x).

use placemat_core::board::{
    Board, Boxed, Colour, Element, ElementId, Fill, FillStyle, Kind, Path, Point, Seed, Size, Text,
};

/// The side of the square every worst board fits in, in world units.
pub const SIDE: i32 = 4000;

/// Adds `kind` with stroke `width` tenths at the top of `b`; false once a limit refuses it.
fn add(b: &mut Board, i: usize, kind: Kind, width: u16) -> bool {
    let (Some(id), Ok(z)) = (ElementId::new(&format!("w{i:05}")), b.next_z()) else {
        return false;
    };
    let mut e = Element::new(id, Seed::new(1).unwrap(), z, kind);
    e.stroke.width = width;
    b.insert(e).is_ok()
}

/// 16-line texts of `line`, `cols` to a row in `cell`-sized cells at font size `size` tenths,
/// added until the string budget refuses one.
fn texts(line: &str, cols: usize, cell: (i32, i32), size: u16) -> Board {
    let content = vec![line; 16].join("\n");
    let mut b = Board::new();
    for i in 0..text_count() {
        let (c, r) = (
            i32::try_from(i % cols).unwrap(),
            i32::try_from(i / cols).unwrap(),
        );
        let mut t = Text::new(Point::new(c * cell.0, r * cell.1), content.clone());
        t.font.size = size;
        if !add(&mut b, i, Kind::Text(t), 20) {
            break;
        }
    }
    b
}

/// Printable ASCII without spaces, so every char draws a glyph.
pub fn text_plain() -> Board {
    let line: String = (0..256u32)
        .map(|k| char::from_u32(0x21 + k % 94).unwrap())
        .collect();
    texts(&line, 16, (250, 250), 16)
}

/// Each U+200B shows as an eight-glyph tag on a band.
pub fn text_tags() -> Board {
    texts(&"\u{200b}".repeat(256), 4, (1000, 500), 8)
}

/// 10,000-point random walks, added until the point budget refuses one.
pub fn ink() -> Board {
    let mut rng = fastrand::Rng::with_seed(7);
    let side = SIDE * 10;
    let mut b = Board::new();
    for i in 0.. {
        let mut at = (side / 2, side / 2);
        let points = (0..10_000)
            .map(|_| {
                at.0 = (at.0 + rng.i32(-400..=400)).clamp(0, side);
                at.1 = (at.1 + rng.i32(-400..=400)).clamp(0, side);
                Point::new(at.0, at.1)
            })
            .collect();
        if !add(
            &mut b,
            i,
            Kind::Freedraw(Path::new(Point::new(0, 0), points)),
            40,
        ) {
            break;
        }
    }
    b
}

/// `n` cross-hatched boxes stacked over the square, each at the hachure line cap.
pub fn hatched(n: usize) -> Board {
    let mut b = Board::new();
    for i in 0..n {
        let mut body = Boxed::new(Point::new(0, 0), Size::new(SIDE, SIDE));
        body.fill = Fill::Colour {
            colour: Colour::rgb(0xa5, 0xd8, 0xff),
            style: FillStyle::CrossHatch,
        };
        assert!(add(&mut b, i, Kind::Rect(body), 1), "box {i} refused");
    }
    b
}

/// `EXPORT_TEXTS` from the environment, or no limit short of the string budget.
pub fn text_count() -> usize {
    std::env::var("EXPORT_TEXTS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(usize::MAX)
}

/// `EXPORT_BOXES` from the environment, or 128.
pub fn boxes() -> usize {
    std::env::var("EXPORT_BOXES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(128)
}

/// This process's peak resident memory in MiB, from `VmHWM`.
pub fn peak_mib() -> f64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let kb = status
        .lines()
        .find_map(|l| l.strip_prefix("VmHWM:"))
        .unwrap();
    kb.trim()
        .trim_end_matches("kB")
        .trim()
        .parse::<f64>()
        .unwrap()
        / 1024.0
}
