//! Measures the worst boards as the export would write and rasterise them: SVG bytes, glyph
//! and tag counts, PNG size and the process's peak memory. Each case runs alone, by name.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::time::Instant;

use placemat_core::board::Board;
use placemat_core::font::HAND_TTF;
use placemat_core::scene::{FixedAdvance, Op, Rect, Scene};
use resvg::{tiny_skia, usvg};

use crate::worst;

const MARGIN: f64 = 16.0;
const ADVANCE_EM: f64 = 0.6;
const LINE_HEIGHT_EM: f64 = 1.25;
const BASELINE_EM: f64 = 0.9;
const PIXELS_MAX: f64 = 67_108_864.0;
const SIDE_PX_MAX: f64 = 16_384.0;

#[test]
#[ignore = "measurement; run alone"]
fn text_plain() {
    run("text_plain", &worst::text_plain());
}

#[test]
#[ignore = "measurement; run alone"]
fn text_tags() {
    run("text_tags", &worst::text_tags());
}

#[test]
#[ignore = "measurement; run alone"]
fn ink() {
    run("ink", &worst::ink());
}

#[test]
#[ignore = "measurement; run alone"]
fn hatched() {
    run("hatched", &worst::hatched(worst::boxes()));
}

/// A number in hundredths: the whole part, then up to two decimals with trailing zeros trimmed.
fn num(v: f64) -> String {
    let h = (v * 100.0).round() as i64;
    let (sign, a) = (if h < 0 { "-" } else { "" }, h.unsigned_abs());
    let (whole, frac) = (a / 100, a % 100);
    match frac {
        0 => format!("{sign}{whole}"),
        f if f % 10 == 0 => format!("{sign}{whole}.{}", f / 10),
        f => format!("{sign}{whole}.{f:02}"),
    }
}

/// `v` to eight significant digits, without an exponent.
fn sig8(v: f64) -> String {
    let decimals = (7 - v.abs().log10().floor() as i32).max(0) as usize;
    format!("{v:.decimals$}")
}

/// A glyph outline as path data in font units, y pointing down.
struct Outline(String);

impl ttf_parser::OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        let _ = write!(self.0, "M{} {}", num(x.into()), num(-f64::from(y)));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let _ = write!(self.0, "L{} {}", num(x.into()), num(-f64::from(y)));
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let p = [x1, -y1, x, -y].map(|v| num(v.into()));
        let _ = write!(self.0, "Q{} {} {} {}", p[0], p[1], p[2], p[3]);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let p = [x1, -y1, x2, -y2, x, -y].map(|v| num(v.into()));
        let _ = write!(
            self.0,
            "C{} {} {} {} {} {}",
            p[0], p[1], p[2], p[3], p[4], p[5]
        );
    }
    fn close(&mut self) {
        self.0.push('Z');
    }
}

/// Writes `board` as an SVG, prints its sizes, then (unless `EXPORT_PNG=0`) rasterises it in
/// the export's order, dropping each stage's input before the next, and prints the peak last.
fn run(case: &str, board: &Board) {
    let started = Instant::now();
    let face = ttf_parser::Face::parse(HAND_TTF, 0).unwrap();
    let upem = f64::from(face.units_per_em());
    let scene = Scene::build(
        board,
        &FixedAdvance::new(ADVANCE_EM as f32, LINE_HEIGHT_EM as f32),
    );
    let b = scene.bounds().unwrap();
    let (x, y) = (b.x0 - MARGIN, b.y0 - MARGIN);
    let (w, h) = (b.width() + 2.0 * MARGIN, b.height() + 2.0 * MARGIN);
    let everything = Rect::new(f64::MIN, f64::MIN, f64::MAX, f64::MAX);

    let mut svg = String::new();
    let _ = write!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{} {} {} {}" width="{}" height="{}">"#,
        num(x),
        num(y),
        num(w),
        num(h),
        num(w),
        num(h)
    );
    let _ = write!(
        svg,
        r##"<rect x="{}" y="{}" width="{}" height="{}" fill="#ffffff"/>"##,
        num(x),
        num(y),
        num(w),
        num(h)
    );

    // One outline per distinct glyph, so each drawn char is a cheap reference to it.
    let used: BTreeSet<u16> = scene
        .visible(everything)
        .filter_map(|v| v.geometry.label.as_ref())
        .flat_map(|l| l.lines.iter().flat_map(|line| line.text.chars()))
        .filter_map(|c| face.glyph_index(c).filter(|g| g.0 != 0).map(|g| g.0))
        .collect();
    svg.push_str("<defs>");
    for gid in &used {
        let mut o = Outline(String::new());
        face.outline_glyph(ttf_parser::GlyphId(*gid), &mut o);
        let _ = write!(svg, r#"<path id="h{gid}" d="{}"/>"#, o.0);
    }
    svg.push_str("</defs>");

    let (mut elements, mut glyphs, mut tags) = (0usize, 0usize, 0usize);
    for v in scene.visible(everything) {
        elements += 1;
        let _ = write!(
            svg,
            r#"<g transform="translate({} {})">"#,
            num(v.origin.0),
            num(v.origin.1)
        );
        for set in &v.geometry.rough {
            svg.push_str(r#"<path d=""#);
            for op in &set.ops {
                match *op {
                    Op::Move(px, py) => {
                        let _ = write!(svg, "M{} {}", num(px.into()), num(py.into()));
                    }
                    Op::Line(px, py) => {
                        let _ = write!(svg, "L{} {}", num(px.into()), num(py.into()));
                    }
                    Op::Cubic(c) => {
                        let p = c.map(|v| num(v.into()));
                        let _ = write!(
                            svg,
                            "C{} {} {} {} {} {}",
                            p[0], p[1], p[2], p[3], p[4], p[5]
                        );
                    }
                    _ => {}
                }
            }
            svg.push_str(
                r##"" fill="none" stroke="#1e1e1e" stroke-width="2" stroke-linecap="butt" stroke-linejoin="bevel"/>"##,
            );
        }
        if let Some(label) = &v.geometry.label {
            let size = f64::from(label.world_size);
            let s = sig8(size / upem);
            let (lx, ly) = (f64::from(label.at.0), f64::from(label.at.1));
            for (i, line) in label.lines.iter().enumerate() {
                let top = ly + i as f64 * LINE_HEIGHT_EM * size;
                // Tag bands sit under their glyphs, placed by char counts as the layout does.
                for r in &line.hidden {
                    tags += 1;
                    let before = line.text.get(..r.start).unwrap().chars().count() as f64;
                    let len = line.text.get(r.clone()).unwrap().chars().count() as f64;
                    let _ = write!(
                        svg,
                        r##"<rect x="{}" y="{}" width="{}" height="{}" fill="#f7f7f9"/>"##,
                        num(lx + before * ADVANCE_EM * size),
                        num(top),
                        num(len * ADVANCE_EM * size),
                        num(LINE_HEIGHT_EM * size)
                    );
                }
                let mut gx = lx;
                let gy = top + BASELINE_EM * size;
                for c in line.text.chars() {
                    let gid = face.glyph_index(c).filter(|g| g.0 != 0);
                    if let Some(g) = gid {
                        glyphs += 1;
                        let _ = write!(
                            svg,
                            r##"<use href="#h{}" fill="#1e1e1e" fill-rule="nonzero" transform="translate({} {}) scale({s})"/>"##,
                            g.0,
                            num(gx),
                            num(gy)
                        );
                    }
                    gx += gid
                        .and_then(|g| face.glyph_hor_advance(g))
                        .map_or(size, |a| f64::from(a) * size / upem);
                }
            }
        }
        svg.push_str("</g>");
    }
    svg.push_str("</svg>");
    drop(scene);
    let svg_bytes = svg.len();
    let mut out = format!(
        "{case}: elements {elements} svg_bytes {svg_bytes} glyphs {glyphs} tags {tags} svg_s {:.2}",
        started.elapsed().as_secs_f64()
    );

    if std::env::var("EXPORT_PNG").as_deref() != Ok("0") {
        let started = Instant::now();
        let tree = usvg::Tree::from_data(svg.as_bytes(), &usvg::Options::default()).unwrap();
        drop(svg);
        let scale = 2.0_f64
            .min((PIXELS_MAX / (w * h)).sqrt())
            .min(SIDE_PX_MAX / w)
            .min(SIDE_PX_MAX / h);
        let (pw, ph) = ((w * scale).ceil() as u32, (h * scale).ceil() as u32);
        let mut pixmap = tiny_skia::Pixmap::new(pw, ph).unwrap();
        let t = tiny_skia::Transform::from_scale(scale as f32, scale as f32);
        resvg::render(&tree, t, &mut pixmap.as_mut());
        drop(tree);
        let png = pixmap.encode_png().unwrap();
        let _ = write!(
            out,
            " | png {pw}x{ph} scale {scale:.4} png_bytes {} png_s {:.2}",
            png.len(),
            started.elapsed().as_secs_f64()
        );
    }
    let _ = write!(out, " | peak_mib {:.1}", worst::peak_mib());
    println!("{out}");
}
