//! The SVG writer: one group per element in paint order, one path per painted op set, all
//! streamed through a writer that refuses to pass the byte and node caps.

use std::fmt;
use std::io::{self, BufWriter, Write};

use super::{ExportError, Options, Stats};
use crate::board::{Board, Colour};
use crate::font::BundledMeasure;
use crate::scene::{Op, Paint, Rect, Scene, dash_array, fill_of, set_style};

/// `v` in integer hundredths with trailing zeros trimmed, never `-0`; the writer streams the
/// same text through [`Num`].
#[cfg(test)]
pub(super) fn num(v: f64) -> String {
    Num(v).to_string()
}

/// A number written as `num` describes, without an allocation.
struct Num(f64);

impl fmt::Display for Num {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let h = (self.0 * 100.0).round() as i64;
        let sign = if h < 0 { "-" } else { "" };
        let (int, frac) = (h.unsigned_abs() / 100, h.unsigned_abs() % 100);
        match frac {
            0 => write!(f, "{sign}{int}"),
            _ if frac % 10 == 0 => write!(f, "{sign}{int}.{}", frac / 10),
            _ => write!(f, "{sign}{int}.{frac:02}"),
        }
    }
}

/// Counts bytes and usvg nodes on their way to `inner`, failing a write that would pass either
/// cap and remembering that the cap, not the sink, stopped it.
struct Capped<W: Write> {
    inner: W,
    bytes: usize,
    bytes_max: usize,
    nodes: usize,
    nodes_max: usize,
    over: bool,
}

impl<W: Write> Capped<W> {
    fn refuse(&mut self) -> io::Error {
        self.over = true;
        io::Error::other("export cap reached")
    }

    /// Counts the usvg node the next start tag builds; the count may not pass `nodes_max`.
    fn node(&mut self) -> io::Result<()> {
        self.nodes = self.nodes.saturating_add(1);
        if self.nodes > self.nodes_max {
            return Err(self.refuse());
        }
        Ok(())
    }
}

impl<W: Write> Write for Capped<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.bytes.saturating_add(buf.len()) > self.bytes_max {
            return Err(self.refuse());
        }
        let n = self.inner.write(buf)?;
        self.bytes += n;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Writes `board` as described in [`super::write_svg`].
pub(super) fn write(
    board: &Board,
    options: &Options,
    out: &mut impl Write,
    cap: usize,
    nodes: usize,
) -> Result<Stats, ExportError> {
    let scene = Scene::build(board, &BundledMeasure);
    let bounds = scene.bounds().ok_or(ExportError::Empty)?;
    let margin = f64::from(options.margin);
    let margin = if margin.is_finite() {
        margin.max(0.0)
    } else {
        0.0
    };
    let frame = [
        bounds.x0 - margin,
        bounds.y0 - margin,
        bounds.width() + 2.0 * margin,
        bounds.height() + 2.0 * margin,
    ];
    // usvg's root counts before any tag does.
    let mut w = Capped {
        inner: BufWriter::new(out),
        bytes: 0,
        bytes_max: cap,
        nodes: 1,
        nodes_max: nodes,
        over: false,
    };
    match document(&mut w, board, &scene, bounds, options, frame).and_then(|()| w.flush()) {
        Ok(()) => Ok(Stats {
            missing_glyphs: 0,
            nodes: w.nodes,
        }),
        Err(_) if w.over => Err(ExportError::TooLarge {
            width: frame[2].ceil() as u32,
            height: frame[3].ceil() as u32,
        }),
        Err(e) => Err(ExportError::Io(e)),
    }
}

fn document<W: Write>(
    w: &mut Capped<W>,
    board: &Board,
    scene: &Scene,
    bounds: Rect,
    options: &Options,
    [x, y, width, height]: [f64; 4],
) -> io::Result<()> {
    let (x, y, width, height) = (Num(x), Num(y), Num(width), Num(height));
    w.node()?;
    writeln!(
        w,
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{x} {y} {width} {height}" width="{width}" height="{height}">"#
    )?;
    if let Some(bg) = options.background {
        w.node()?;
        write!(
            w,
            r#"<rect x="{x}" y="{y}" width="{width}" height="{height}""#
        )?;
        paint_colour(w, "fill", bg)?;
        writeln!(w, "/>")?;
    }
    for v in scene.visible(bounds) {
        let Some(e) = board.get(v.id) else {
            continue;
        };
        w.node()?;
        writeln!(
            w,
            r#"<g transform="translate({} {})">"#,
            Num(v.origin.0),
            Num(v.origin.1)
        )?;
        let geometry = v.geometry;
        for set in &geometry.rough {
            let Some(style) = set_style(set.kind, &e.stroke, fill_of(&e.kind), 1.0) else {
                continue;
            };
            // Thin ink paints its spine as a hairline, as the screen does.
            let ops = match (&geometry.spine, style.spine) {
                (Some(spine), true) => &spine.ops,
                _ => &set.ops,
            };
            w.node()?;
            write!(w, r#"<path d=""#)?;
            path_data(w, ops)?;
            write!(w, "\"")?;
            match style.paint {
                Paint::Fill { nonzero } => {
                    paint_colour(w, "fill", style.colour)?;
                    let rule = if nonzero { "nonzero" } else { "evenodd" };
                    write!(w, r#" fill-rule="{rule}""#)?;
                }
                Paint::Stroke { width, dashed } => {
                    write!(w, r#" fill="none""#)?;
                    paint_colour(w, "stroke", style.colour)?;
                    write!(
                        w,
                        r#" stroke-width="{}" stroke-linecap="butt" stroke-linejoin="bevel""#,
                        Num(f64::from(width))
                    )?;
                    let dash = dashed
                        .then(|| dash_array(e.stroke.dash, width, polygon_length(ops) as f32))
                        .flatten();
                    if let Some([on, off]) = dash {
                        let (on, off) = (Num(f64::from(on)), Num(f64::from(off)));
                        write!(w, r#" stroke-dasharray="{on} {off}""#)?;
                    }
                }
            }
            writeln!(w, "/>")?;
        }
        writeln!(w, "</g>")?;
    }
    writeln!(w, "</svg>")
}

/// ` {attr}="#rrggbb"`, then ` {attr}-opacity="{a}"` unless the colour is opaque.
fn paint_colour(w: &mut impl Write, attr: &str, colour: Colour) -> io::Result<()> {
    let [r, g, b, a] = colour.channels();
    write!(w, r##" {attr}="#{r:02x}{g:02x}{b:02x}""##)?;
    if a != 255 {
        write!(w, r#" {attr}-opacity="{}""#, Num(f64::from(a) / 255.0))?;
    }
    Ok(())
}

fn path_data(w: &mut impl Write, ops: &[Op]) -> io::Result<()> {
    let n = |v: f32| Num(f64::from(v));
    for (i, op) in ops.iter().enumerate() {
        let gap = if i == 0 { "" } else { " " };
        match *op {
            Op::Move(x, y) => write!(w, "{gap}M{} {}", n(x), n(y))?,
            Op::Line(x, y) => write!(w, "{gap}L{} {}", n(x), n(y))?,
            Op::Cubic([x1, y1, x2, y2, x, y]) => write!(
                w,
                "{gap}C{} {} {} {} {} {}",
                n(x1),
                n(y1),
                n(x2),
                n(y2),
                n(x),
                n(y)
            )?,
        }
    }
    Ok(())
}

/// The length of the ops' control polygon in world units, which sizes the dash pattern.
fn polygon_length(ops: &[Op]) -> f64 {
    let mut at = (0.0_f64, 0.0_f64);
    let mut len = 0.0;
    let mut step = |p: (f32, f32), at: &mut (f64, f64)| {
        let p = (f64::from(p.0), f64::from(p.1));
        len += (p.0 - at.0).hypot(p.1 - at.1);
        *at = p;
    };
    for op in ops {
        match *op {
            Op::Move(x, y) => at = (f64::from(x), f64::from(y)),
            Op::Line(x, y) => step((x, y), &mut at),
            Op::Cubic([x1, y1, x2, y2, x, y]) => {
                step((x1, y1), &mut at);
                step((x2, y2), &mut at);
                step((x, y), &mut at);
            }
        }
    }
    len
}
