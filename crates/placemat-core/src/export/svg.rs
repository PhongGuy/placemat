//! The SVG writer: one group per element in paint order, one path per painted op set, labels
//! as uses of shared glyph outlines, all streamed through a writer that refuses to pass the
//! byte and node caps.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io::{self, BufWriter, Write};

use super::{Cap, ExportError, Options, Stats};
use crate::board::{Align, Board, Colour, FontFamily};
use crate::font::{BundledMeasure, GlyphOp, missing_advance_em};
use crate::scene::{
    LINE_HEIGHT_EM, Label, Op, Paint, Rect, Scene, TextMeasure, Visible, dash_array, fill_of,
    set_style, stroke_px,
};
use crate::text::draws_nothing;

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

/// How a frame builds its scene: [`Scene::build`] in full, or [`Scene::outline`] to cull by.
pub(super) type Build = fn(&Board, &dyn TextMeasure) -> Scene;

/// The outline scene of `board` framed by the content bounds plus the margin; `Empty` when
/// nothing draws. Its fill lines are built only while an element is written.
pub(super) fn frame(board: &Board, options: &Options) -> Result<Framed, ExportError> {
    around(Scene::outline(board, &M), options)
}

/// `scene` framed by its bounds plus the margin; `Empty` when nothing draws.
fn around(scene: Scene, options: &Options) -> Result<Framed, ExportError> {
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

/// [`frame_built`] with the full scene.
#[cfg(test)]
pub(super) fn frame_view(
    board: &Board,
    options: &Options,
    region: Option<Rect>,
) -> Result<Framed, ExportError> {
    frame_built(board, options, region, Scene::build)
}

/// The scene `build` makes of `board`, framed by `region` exactly and culled to it, or as
/// [`frame`] frames it without one. A region frames even an empty board, so only a whole view
/// can be `Empty`.
pub(super) fn frame_built(
    board: &Board,
    options: &Options,
    region: Option<Rect>,
    build: Build,
) -> Result<Framed, ExportError> {
    let scene = build(board, &M);
    let Some(r) = region else {
        return around(scene, options);
    };
    Ok(Framed {
        scene,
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
        // Built for this element alone and dropped before the next, so one element's fill
        // lines are in memory at a time.
        let geometry = scene.full(&v, board, &M);
        let full = Visible {
            geometry: &geometry,
            fill: None,
            ..v
        };
        missing += element(w, board, &full, &glyphs)?;
    }
    writeln!(w, "</svg>")?;
    Ok(missing)
}

/// Writes the framed scene as complete SVG documents of whole elements in scene order, each
/// closed once its elements' bytes reach `min_bytes` (0: one element each), and hands each to
/// `each`. Every document has the export's header and viewBox and only the glyph defs its own
/// labels use; the background rect is in the first only.
///
/// Fill lines the scene left out are built just before their element is written and dropped
/// right after, so memory holds one element's lines and one batch. `stop` is asked once before
/// any element and once before each, and the bytes and nodes the one whole SVG would hold are
/// counted as elements are written, `TooLarge` the moment either passes `cap` or `nodes`.
pub(super) fn drafted(
    framed: &Framed,
    board: &Board,
    options: &Options,
    limits: &Limits,
    stop: &dyn Fn() -> bool,
    each: &mut dyn FnMut(&[u8]) -> Result<(), ExportError>,
) -> Result<(), ExportError> {
    let Framed {
        scene,
        bounds,
        frame,
    } = framed;
    let Limits {
        cap,
        nodes,
        min_bytes,
    } = *limits;
    let mut batch = Batch::new(
        options.background,
        *frame,
        Capped {
            inner: Vec::new(),
            bytes: 0,
            bytes_max: cap,
            nodes: 1,
            nodes_max: nodes,
            over: false,
        },
    );
    // The whole SVG's header and close are charged up front, its glyph defs as each glyph
    // first appears, so the count ends where one document's would.
    batch.charge(|w| {
        header(w, options.background, *frame)?;
        writeln!(w, "</svg>")
    })?;
    let mut defined = BTreeSet::new();
    if stop() {
        return Err(ExportError::Cancelled);
    }
    for v in scene.visible(*bounds) {
        if stop() {
            return Err(ExportError::Cancelled);
        }
        let geometry = scene.full(&v, board, &M);
        let full = Visible {
            geometry: &geometry,
            fill: None,
            ..v
        };
        batch.add(board, &full)?;
        // The element's bytes are all the drawing needs, so its lines go before `each` runs.
        drop(geometry);
        batch.charge_defs(&mut defined)?;
        batch.close_at(min_bytes, each)?;
    }
    batch.finish(each)
}

/// The SVG's byte and node caps and the fewest element bytes in one batch.
#[derive(Clone, Copy)]
pub(super) struct Limits {
    pub(super) cap: usize,
    pub(super) nodes: usize,
    pub(super) min_bytes: usize,
}

/// One document in the making: the element groups written so far and the glyphs they use,
/// wrapped in the export's header and defs when it closes. The background goes in the first.
struct Batch {
    body: Capped<Vec<u8>>,
    glyphs: Glyphs,
    background: Option<Colour>,
    frame: [f64; 4],
    emitted: bool,
}

impl Batch {
    fn new(background: Option<Colour>, frame: [f64; 4], body: Capped<Vec<u8>>) -> Self {
        Batch {
            body,
            glyphs: Glyphs::new(),
            background,
            frame,
            emitted: false,
        }
    }

    /// `e` as `body` failed it: `TooLarge` in world units when the cap refused, else `Io`.
    fn failed(&self, e: io::Error) -> ExportError {
        if self.body.over {
            ExportError::TooLarge {
                width: self.frame[2].ceil() as u32,
                height: self.frame[3].ceil() as u32,
                cap: Cap::Detail,
            }
        } else {
            ExportError::Io(e)
        }
    }

    /// Writes `v`'s group into the body and its glyphs into the set.
    fn add(&mut self, board: &Board, v: &Visible<'_>) -> Result<(), ExportError> {
        add_glyphs(&mut self.glyphs, v);
        match element(&mut self.body, board, v, &self.glyphs) {
            Ok(_) => Ok(()),
            Err(e) => Err(self.failed(e)),
        }
    }

    /// Counts what `write` writes against the body's caps without keeping it.
    fn charge(
        &mut self,
        write: impl FnOnce(&mut Capped<io::Sink>) -> io::Result<()>,
    ) -> Result<(), ExportError> {
        tally(&mut self.body, write).map_err(|e| self.failed(e))
    }

    /// Charges the def of every outlined glyph in the set that `defined` lacks, and the defs
    /// block itself with the first.
    fn charge_defs(&mut self, defined: &mut BTreeSet<(Face, u16)>) -> Result<(), ExportError> {
        let glyphs = &self.glyphs;
        tally(&mut self.body, |w| {
            for (&(face, g), ops) in glyphs {
                let Some(ops) = ops else {
                    continue;
                };
                if defined.is_empty() {
                    defs_open(w)?;
                    defs_close(w)?;
                }
                if defined.insert((face, g)) {
                    glyph_def(w, face.prefix(), g, ops)?;
                }
            }
            Ok(())
        })
        .map_err(|e| self.failed(e))
    }

    /// Hands the batch to `each` once its body holds at least `min_bytes` (0: every element).
    fn close_at(
        &mut self,
        min_bytes: usize,
        each: &mut dyn FnMut(&[u8]) -> Result<(), ExportError>,
    ) -> Result<(), ExportError> {
        // A skipped element writes nothing, so an empty body never makes a document of its own.
        if self.body.inner.is_empty() || self.body.inner.len() < min_bytes {
            return Ok(());
        }
        let doc = self.emit().map_err(ExportError::Io)?;
        each(&doc)
    }

    /// Hands any open batch to `each`; with no element written, one document still paints
    /// the background.
    fn finish(
        mut self,
        each: &mut dyn FnMut(&[u8]) -> Result<(), ExportError>,
    ) -> Result<(), ExportError> {
        if self.body.inner.is_empty() && self.emitted {
            return Ok(());
        }
        let doc = self.emit().map_err(ExportError::Io)?;
        each(&doc)
    }

    fn emit(&mut self) -> io::Result<Vec<u8>> {
        let mut doc = uncapped(Vec::new());
        header(&mut doc, self.background.take(), self.frame)?;
        glyph_defs(&mut doc, &self.glyphs)?;
        doc.write_all(&self.body.inner)?;
        writeln!(doc, "</svg>")?;
        self.body.inner.clear();
        self.glyphs.clear();
        self.emitted = true;
        Ok(doc.inner)
    }
}

/// Runs `write` on a sink that carries `body`'s counts and caps, then keeps the counts.
fn tally(
    body: &mut Capped<Vec<u8>>,
    write: impl FnOnce(&mut Capped<io::Sink>) -> io::Result<()>,
) -> io::Result<()> {
    let mut sink = Capped {
        inner: io::sink(),
        bytes: body.bytes,
        bytes_max: body.bytes_max,
        nodes: body.nodes,
        nodes_max: body.nodes_max,
        over: false,
    };
    let done = write(&mut sink);
    (body.bytes, body.nodes) = (sink.bytes, sink.nodes);
    body.over |= sink.over;
    done
}

/// A writer that counts but never refuses, for documents of elements already counted.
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
    defs_open(w)?;
    for (prefix, g, ops) in outlined {
        glyph_def(w, prefix, g, ops)?;
    }
    defs_close(w)
}

fn defs_open<W: Write>(w: &mut Capped<W>) -> io::Result<()> {
    w.node()?;
    writeln!(w, "<defs>")
}

fn defs_close<W: Write>(w: &mut Capped<W>) -> io::Result<()> {
    writeln!(w, "</defs>")
}

/// One glyph's def: its outline in font units under the id its uses point at.
fn glyph_def<W: Write>(w: &mut Capped<W>, prefix: char, g: u16, ops: &[GlyphOp]) -> io::Result<()> {
    w.node()?;
    write!(w, r#"<path id="{prefix}{g}" d=""#)?;
    glyph_data(w, ops)?;
    writeln!(w, "\"/>")
}

/// Writes a label's lines aligned within its widest line: per line the tag bands, then a use
/// per outlined glyph and a hollow box per char the face lacks. Lacked marks over one char share
/// a small box, and a char that draws nothing gets none. Returns how many chars were lacked.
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
                        .unwrap_or_else(|| missing_advance_em(c) * size),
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
        // The middle of the last char with an advance, which a lacked mark stands over, and
        // whether the marks since then already have their box.
        let mut base = None;
        let mut boxed = false;
        for &(at, c, x, adv) in &chars {
            if adv > 0.0 {
                base = Some(x + adv / 2.0);
                boxed = false;
            }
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
                None if draws_nothing(c) => {}
                None => {
                    missing += 1;
                    // A lacked mark must still leave ink, or `=` under a stroke would read as `=`.
                    // With no char before it the box is centred on the pen, so it stays inside the
                    // picture's margin though such a text has no width.
                    let (x0, x1, bottom) = if adv > 0.0 {
                        (x + 0.1 * adv, x + 0.9 * adv, y)
                    } else if boxed {
                        continue;
                    } else {
                        boxed = true;
                        let mid = base.unwrap_or(x);
                        (mid - 0.1 * em, mid + 0.1 * em, y - 0.6 * em)
                    };
                    let (x0, x1) = (Num(x0), Num(x1));
                    let (y0, y1) = (Num(y - 0.8 * em), Num(bottom));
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
