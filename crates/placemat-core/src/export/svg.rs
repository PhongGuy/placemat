//! The SVG writer: one group per element in paint order, one path per painted op set, labels
//! as uses of shared glyph outlines, all streamed through a writer that refuses to pass the
//! byte and node caps.

use std::collections::BTreeMap;
use std::fmt;
use std::io::{self, BufWriter, Write};

use super::{Cap, ExportError, Options, Stats};
use crate::board::{Align, Board, Colour, FontFamily};
use crate::font::{BundledMeasure, GlyphOp, MISSING_ADVANCE_EM};
use crate::scene::{
    LINE_HEIGHT_EM, Label, Op, Paint, Rect, Scene, TextMeasure, Visible, dash_array, fill_of,
    set_style, stroke_px,
};

const M: BundledMeasure = BundledMeasure;

/// The band behind a hidden character's tag: the light theme's `muted.background`.
const MUTED_BACKGROUND: Colour = Colour::rgb(0xf7, 0xf7, 0xf9);
/// A tag's glyphs: the light theme's `muted.foreground`.
const MUTED_FOREGROUND: Colour = Colour::rgb(0x52, 0x52, 0x5e);

/// `v` in integer hundredths with trailing zeros trimmed, never `-0`; the writer streams the
/// same text through [`Num`].
#[cfg(test)]
pub(super) fn num(v: f64) -> String {
    Num(v).to_string()
}

/// `v` to eight significant digits, trailing zeros trimmed.
pub(super) fn sig8(v: f64) -> String {
    let digits = (7.0 - v.abs().log10().floor()).clamp(0.0, 15.0) as usize;
    let s = format!("{v:.digits$}");
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        s
    }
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

/// A board's scene and the frame its viewBox writes, so the SVG and the PNG size agree.
pub(super) struct Framed {
    scene: Scene,
    bounds: Rect,
    /// The viewBox: x, y, width and height in world units, before rounding to hundredths.
    pub(super) frame: [f64; 4],
}

#[cfg(test)]
impl Framed {
    pub(super) fn scene_mut(&mut self) -> &mut Scene {
        &mut self.scene
    }
}

/// The scene of `board` framed by the content bounds plus the margin; `Empty` when nothing draws.
pub(super) fn frame(board: &Board, options: &Options) -> Result<Framed, ExportError> {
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
    Ok(Framed {
        scene,
        bounds,
        frame,
    })
}

/// The scene of `board` framed by `region` exactly, culled to it, or by [`frame`] without one.
/// A region frames even an empty board, so only a whole view can be `Empty`.
pub(super) fn frame_view(
    board: &Board,
    options: &Options,
    region: Option<Rect>,
) -> Result<Framed, ExportError> {
    let Some(r) = region else {
        return frame(board, options);
    };
    Ok(Framed {
        scene: Scene::build(board, &BundledMeasure),
        bounds: r,
        frame: [r.x0, r.y0, r.width(), r.height()],
    })
}

/// How many elements the framed view meets, drawn or not.
pub(super) fn drawn(framed: &Framed) -> usize {
    framed.scene.visible(framed.bounds).count()
}

/// `v` as the writer writes it, rounded to hundredths.
pub(super) fn written(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// Writes `board` as described in [`super::write_svg`].
pub(super) fn write(
    board: &Board,
    options: &Options,
    out: &mut impl Write,
    cap: usize,
    nodes: usize,
) -> Result<Stats, ExportError> {
    write_framed(&frame(board, options)?, board, options, out, cap, nodes)
}

/// Writes the framed scene of `board`; a cap overrun is `TooLarge` in world units.
pub(super) fn write_framed(
    framed: &Framed,
    board: &Board,
    options: &Options,
    out: &mut impl Write,
    cap: usize,
    nodes: usize,
) -> Result<Stats, ExportError> {
    let Framed {
        scene,
        bounds,
        frame,
    } = framed;
    // usvg's root counts before any tag does.
    let mut w = Capped {
        inner: BufWriter::new(out),
        bytes: 0,
        bytes_max: cap,
        nodes: 1,
        nodes_max: nodes,
        over: false,
    };
    match document(&mut w, board, scene, *bounds, options, *frame)
        .and_then(|missing| w.flush().map(|()| missing))
    {
        Ok(missing_glyphs) => Ok(Stats {
            missing_glyphs,
            nodes: w.nodes,
        }),
        Err(_) if w.over => Err(ExportError::TooLarge {
            width: frame[2].ceil() as u32,
            height: frame[3].ceil() as u32,
            cap: Cap::Detail,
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
    frame: [f64; 4],
) -> io::Result<usize> {
    header(w, options.background, frame)?;
    let mut glyphs = Glyphs::new();
    for v in scene.visible(bounds) {
        add_glyphs(&mut glyphs, &v);
    }
    glyph_defs(w, &glyphs)?;
    let mut missing = 0;
    for v in scene.visible(bounds) {
        missing += element(w, board, &v, &glyphs)?;
    }
    writeln!(w, "</svg>")?;
    Ok(missing)
}

/// Writes the framed scene as complete SVG documents of whole elements in scene order, each
/// closed once its elements' bytes reach `min_bytes` (0: one element each), and hands each to
/// `each`. Every document has the export's header and viewBox and only the glyph defs its own
/// labels use; the background rect is in the first only.
pub(super) fn batches(
    framed: &Framed,
    board: &Board,
    options: &Options,
    min_bytes: usize,
    each: &mut dyn FnMut(&[u8]) -> Result<(), ExportError>,
) -> Result<(), ExportError> {
    let Framed {
        scene,
        bounds,
        frame,
    } = framed;
    // One linear cull, then one walk: each element's group goes into the body and its glyphs
    // into the batch's set, and a full body is wrapped in its own header and defs.
    let visible: Vec<Visible<'_>> = scene.visible(*bounds).collect();
    let mut body = uncapped(Vec::new());
    let mut glyphs = Glyphs::new();
    let mut background = options.background;
    let mut emitted = false;
    let mut emit = |body: &mut Capped<Vec<u8>>, glyphs: &mut Glyphs| -> io::Result<Vec<u8>> {
        let mut doc = uncapped(Vec::new());
        header(&mut doc, background.take(), *frame)?;
        glyph_defs(&mut doc, glyphs)?;
        doc.write_all(&body.inner)?;
        writeln!(doc, "</svg>")?;
        body.inner.clear();
        glyphs.clear();
        Ok(doc.inner)
    };
    for (i, v) in visible.iter().enumerate() {
        add_glyphs(&mut glyphs, v);
        element(&mut body, board, v, &glyphs).map_err(ExportError::Io)?;
        let last = i + 1 == visible.len();
        // A skipped element writes nothing, so an empty body never makes a document of its own.
        if !body.inner.is_empty() && (body.inner.len() >= min_bytes || last) {
            each(&emit(&mut body, &mut glyphs).map_err(ExportError::Io)?)?;
            emitted = true;
        }
    }
    // With no element written, one document still paints the background.
    if !emitted {
        each(&emit(&mut body, &mut glyphs).map_err(ExportError::Io)?)?;
    }
    Ok(())
}

/// A writer that counts but never refuses, for documents whose whole the cap pass accepted.
fn uncapped<W: Write>(inner: W) -> Capped<W> {
    Capped {
        inner,
        bytes: 0,
        bytes_max: usize::MAX,
        nodes: 1,
        nodes_max: usize::MAX,
        over: false,
    }
}

/// The opening `<svg>` tag with the viewBox, then the background rect when there is one.
fn header<W: Write>(
    w: &mut Capped<W>,
    background: Option<Colour>,
    [x, y, width, height]: [f64; 4],
) -> io::Result<()> {
    let (x, y, width, height) = (Num(x), Num(y), Num(width), Num(height));
    w.node()?;
    writeln!(
        w,
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{x} {y} {width} {height}" width="{width}" height="{height}">"#
    )?;
    if let Some(bg) = background {
        w.node()?;
        write!(
            w,
            r#"<rect x="{x}" y="{y}" width="{width}" height="{height}""#
        )?;
        paint_colour(w, "fill", bg)?;
        writeln!(w, "/>")?;
    }
    Ok(())
}

/// One element's group: a path per painted op set, then its label. Returns the boxes drawn
/// for chars the face lacks; `glyphs` must hold every glyph the label uses.
fn element<W: Write>(
    w: &mut Capped<W>,
    board: &Board,
    v: &Visible<'_>,
    glyphs: &Glyphs,
) -> io::Result<usize> {
    let Some(e) = board.get(v.id) else {
        return Ok(0);
    };
    let mut missing = 0;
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
        // Thin ink paints its spine as a hairline, as the screen does; the origin comes from
        // whichever set is painted.
        let painted = match (&geometry.spine, style.spine) {
            (Some(spine), true) => spine,
            _ => set,
        };
        let at = painted.at;
        w.node()?;
        write!(w, r#"<path d=""#)?;
        path_data(w, painted.ops())?;
        write!(w, "\"")?;
        if at != (0.0, 0.0) {
            write!(w, r#" transform="translate({} {})""#, Num(at.0), Num(at.1))?;
        }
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
                    r#" stroke-width="{}" stroke-linecap="round" stroke-linejoin="bevel""#,
                    Num(f64::from(width))
                )?;
                // The pattern scales from the stored width, not the wider width a dash draws at.
                let len = || polygon_length(painted.ops()) as f32;
                let base = stroke_px(e.stroke.width, 1.0);
                let dash = dashed
                    .then(|| dash_array(e.stroke.dash, base, len()))
                    .flatten();
                if let Some([on, off]) = dash {
                    let (on, off) = (Num(f64::from(on)), Num(f64::from(off)));
                    write!(w, r#" stroke-dasharray="{on} {off}""#)?;
                }
            }
        }
        writeln!(w, "/>")?;
    }
    if let Some(label) = &geometry.label {
        missing += label_glyphs(w, label, e.stroke.colour, glyphs)?;
    }
    writeln!(w, "</g>")?;
    Ok(missing)
}

/// A label's size when it draws anything: finite and above 0.
fn drawn_size(label: &Label) -> Option<f32> {
    (label.world_size.is_finite() && label.world_size > 0.0).then_some(label.world_size)
}

/// A bundled face, which keys the glyph defs so two faces never share one: Hand sorts first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Face {
    Hand,
    Inter,
}

impl Face {
    fn of(family: FontFamily) -> Self {
        match family {
            FontFamily::Hand => Self::Hand,
            FontFamily::Normal | FontFamily::Code => Self::Inter,
        }
    }

    /// The def id prefix.
    fn prefix(self) -> char {
        match self {
            Self::Hand => 'h',
            Self::Inter => 'i',
        }
    }
}

/// Every (face, glyph id) a visible label draws, with its outline parsed once; a blank glyph
/// such as a space maps to None, so it gets neither a def nor a use.
type Glyphs = BTreeMap<(Face, u16), Option<Vec<GlyphOp>>>;

/// Adds the [`Glyphs`] of `v`'s label to `set`, parsing only outlines it does not hold yet.
fn add_glyphs(set: &mut Glyphs, v: &Visible<'_>) {
    let Some(label) = &v.geometry.label else {
        return;
    };
    if drawn_size(label).is_none() {
        return;
    }
    let face = Face::of(label.family);
    for c in label.lines.iter().flat_map(|l| l.text.chars()) {
        if let Some(g) = M.glyph(c, label.family) {
            set.entry((face, g))
                .or_insert_with(|| M.outline(label.family, g));
        }
    }
}

/// The one `<defs>` block, each glyph's outline in font units, written only when a glyph draws.
fn glyph_defs<W: Write>(w: &mut Capped<W>, glyphs: &Glyphs) -> io::Result<()> {
    let mut outlined = glyphs
        .iter()
        .filter_map(|(&(face, g), ops)| Some((face.prefix(), g, ops.as_deref()?)))
        .peekable();
    if outlined.peek().is_none() {
        return Ok(());
    }
    w.node()?;
    writeln!(w, "<defs>")?;
    for (prefix, g, ops) in outlined {
        w.node()?;
        write!(w, r#"<path id="{prefix}{g}" d=""#)?;
        glyph_data(w, ops)?;
        writeln!(w, "\"/>")?;
    }
    writeln!(w, "</defs>")
}

/// Writes a label's lines aligned within its widest line: per line the tag bands, then a use
/// per outlined glyph and a hollow box per char the face lacks. Returns the boxes drawn.
fn label_glyphs<W: Write>(
    w: &mut Capped<W>,
    label: &Label,
    ink: Colour,
    glyphs: &Glyphs,
) -> io::Result<usize> {
    let Some(size) = drawn_size(label) else {
        return Ok(0);
    };
    let family = label.family;
    let face = Face::of(family);
    let prefix = face.prefix();
    let em = f64::from(size);
    let scale = sig8(em / f64::from(M.units_per_em(family)));
    let line_h = f64::from(LINE_HEIGHT_EM) * em;
    let baseline = f64::from(M.baseline(size, family));
    let widths: Vec<f32> = label
        .lines
        .iter()
        .map(|l| M.line_width(&l.text, size, family))
        .collect();
    let widest = widths.iter().copied().fold(0.0, f32::max);
    let mut missing = 0;
    for (i, (line, width)) in label.lines.iter().zip(&widths).enumerate() {
        let offset = match label.align {
            Align::Left => 0.0,
            Align::Center => (widest - width) / 2.0,
            Align::Right => widest - width,
        };
        let top = label.at.1 + i as f64 * line_h;
        // Each char's byte offset, left edge and advance, so bands and glyphs share one walk.
        let mut x = label.at.0 + f64::from(offset);
        let chars: Vec<(usize, char, f64, f64)> = line
            .text
            .char_indices()
            .map(|(at, c)| {
                let adv = f64::from(
                    M.advance(c, size, family)
                        .unwrap_or(MISSING_ADVANCE_EM * size),
                );
                let here = x;
                x += adv;
                (at, c, here, adv)
            })
            .collect();
        let tagged = |at: usize| line.hidden.iter().any(|r| r.contains(&at));
        for range in &line.hidden {
            let inside = chars.iter().filter(|ch| range.contains(&ch.0));
            let (x0, width) =
                inside.fold((None, 0.0), |(x0, wd), ch| (x0.or(Some(ch.2)), wd + ch.3));
            let Some(x0) = x0 else {
                continue;
            };
            w.node()?;
            write!(
                w,
                r#"<rect x="{}" y="{}" width="{}" height="{}""#,
                Num(x0),
                Num(top),
                Num(width),
                Num(line_h)
            )?;
            paint_colour(w, "fill", MUTED_BACKGROUND)?;
            writeln!(w, "/>")?;
        }
        let y = top + baseline;
        for &(at, c, x, _) in &chars {
            let colour = if tagged(at) { MUTED_FOREGROUND } else { ink };
            match M.glyph(c, family) {
                Some(g) if matches!(glyphs.get(&(face, g)), Some(Some(_))) => {
                    // usvg builds a group and a path for each use.
                    w.node()?;
                    w.node()?;
                    write!(w, r##"<use href="#{prefix}{g}""##)?;
                    paint_colour(w, "fill", colour)?;
                    writeln!(
                        w,
                        r#" fill-rule="nonzero" transform="translate({} {}) scale({scale})"/>"#,
                        Num(x),
                        Num(y)
                    )?;
                }
                // A blank glyph such as a space only advances.
                Some(_) => {}
                None => {
                    missing += 1;
                    let (x0, x1) = (Num(x + 0.1 * em), Num(x + 0.9 * em));
                    let (y0, y1) = (Num(y - 0.8 * em), Num(y));
                    w.node()?;
                    write!(
                        w,
                        r#"<path d="M{x0} {y0} L{x1} {y0} L{x1} {y1} L{x0} {y1} Z" fill="none""#
                    )?;
                    paint_colour(w, "stroke", colour)?;
                    writeln!(w, r#" stroke-width="{}"/>"#, Num(0.05 * em))?;
                }
            }
        }
    }
    Ok(missing)
}

/// A glyph outline's path data in font units, quads kept as `Q`.
fn glyph_data(w: &mut impl Write, ops: &[GlyphOp]) -> io::Result<()> {
    let n = |v: f32| Num(f64::from(v));
    for (i, op) in ops.iter().enumerate() {
        let gap = if i == 0 { "" } else { " " };
        match *op {
            GlyphOp::Move(x, y) => write!(w, "{gap}M{} {}", n(x), n(y))?,
            GlyphOp::Line(x, y) => write!(w, "{gap}L{} {}", n(x), n(y))?,
            GlyphOp::Quad([x1, y1, x, y]) => {
                write!(w, "{gap}Q{} {} {} {}", n(x1), n(y1), n(x), n(y))?;
            }
            GlyphOp::Cubic([x1, y1, x2, y2, x, y]) => write!(
                w,
                "{gap}C{} {} {} {} {} {}",
                n(x1),
                n(y1),
                n(x2),
                n(y2),
                n(x),
                n(y)
            )?,
            GlyphOp::Close => write!(w, "{gap}Z")?,
        }
    }
    Ok(())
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

fn path_data(w: &mut impl Write, ops: impl IntoIterator<Item = Op>) -> io::Result<()> {
    let n = Num;
    for (i, op) in ops.into_iter().enumerate() {
        let gap = if i == 0 { "" } else { " " };
        match op {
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
fn polygon_length(ops: impl IntoIterator<Item = Op>) -> f64 {
    let mut at = (0.0_f64, 0.0_f64);
    let mut len = 0.0;
    let mut step = |p: (f64, f64), at: &mut (f64, f64)| {
        len += (p.0 - at.0).hypot(p.1 - at.1);
        *at = p;
    };
    for op in ops {
        match op {
            Op::Move(x, y) => at = (x, y),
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
