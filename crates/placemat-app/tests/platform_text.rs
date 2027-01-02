//! The bundled fonts in the platform's own text system: the hand face registers, and it shapes
//! Hand as wide as core measures it. Runs without the default harness so the platform is built
//! once on the main thread (macOS requires it) and windowed as production builds it (Windows'
//! headless platform has no real text system). Takes libtest's name filters, `--skip`,
//! `--ignored`, `--include-ignored` and `--list`; every chosen check runs, and a failing one
//! fails the run at its end.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::borrow::Cow;
use std::cell::RefCell;
use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use gpui_kit::base::input::{Textarea, TextareaState, WrappingIndent};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Context, Entity, FontId, FontRun, GlyphId,
    HeadlessAppContext, Hsla, IntoElement, LineLayout, ParentElement as _, PlatformTextSystem,
    Render, Styled as _, TextRun, TextSystem, Window, WindowTextSystem, div, font, px, size,
};
use placemat_app::theme::{self, FONTS};
use placemat_app::viewer;
use placemat_app::viewer::editor::BoardEditor;
use placemat_app::viewer::glyphs::{Frame, frames, scaled, shape_row};
use placemat_app::viewer::measure::{Faces, HAND_FACE, PLAIN_FACE};
use placemat_app::viewer::open::open_board;
use placemat_app::viewer::text_edit::{kit_rows, wrap_box_px};
use placemat_core::board::{
    Board, Boxed, Element, ElementId, FontFamily, Kind, Point, Seed, Size, ZKey, write,
};
use placemat_core::font::{BundledMeasure, HAND_TTF};
use placemat_core::scene::{Camera, LabelLine, TextMeasure, glyph_px, wrapped_label};

#[path = "../../placemat-core/tests/font/painted.rs"]
mod painted;

/// The platform's text system, raw for shaping and wrapped for measuring, with the bundled
/// fonts registered.
struct Text {
    platform: Arc<dyn PlatformTextSystem>,
    text: Arc<TextSystem>,
}

impl Text {
    fn new(platform: Arc<dyn PlatformTextSystem>) -> Self {
        let text = Arc::new(TextSystem::new(Arc::clone(&platform)));
        let mut fonts: Vec<Cow<'static, [u8]>> = FONTS.iter().map(|f| Cow::Borrowed(*f)).collect();
        fonts.push(Cow::Borrowed(HAND_TTF));
        text.add_fonts(fonts).unwrap();
        Self { platform, text }
    }

    /// The platform's shaping of `line` in `face` at `size`, as the painter shapes it.
    fn layout(&self, face: &str, line: &str, size: f32) -> LineLayout {
        let font_id = self.platform.font_id(&font(face.to_owned())).unwrap();
        let runs = [FontRun {
            len: line.len(),
            font_id,
        }];
        self.platform.layout_line(line, px(size), &runs)
    }

    /// The width the platform shapes `line` to in `face`, as the painter would.
    fn shaped(&self, face: &str, line: &str, size: f32) -> f32 {
        f32::from(self.layout(face, line, size).width)
    }
}

fn the_bundled_hand_font_registers_under_its_family_name(t: &Text) {
    let names = t.text.all_font_names();
    assert!(
        names.iter().any(|n| n == HAND_FACE),
        "{HAND_FACE} is not among {} families",
        names.len()
    );
    assert!(
        Faces::from_names(&names).hand_loaded(),
        "the faces miss {HAND_FACE}"
    );
}

fn hand_measures_apart_from_normal_and_as_wide_as_it_shapes(t: &Text) {
    let m = BundledMeasure;
    let line = "AVATAR Tower";
    let hand = m.line_width(line, 20.0, FontFamily::Hand);
    let normal = m.line_width(line, 20.0, FontFamily::Normal);
    assert!(
        (hand - normal).abs() > 1.0,
        "hand {hand} vs normal {normal}"
    );
    let painted = t.shaped(HAND_FACE, line, 20.0);
    assert!(
        (hand - painted).abs() <= 0.5,
        "measured {hand}, shaped {painted}"
    );
}

fn a_label_scaled_from_its_raster_size_spans_its_measured_width(t: &Text) {
    let m = BundledMeasure;
    let line = "AVATAR Tower";
    // 87 px lies between the eighth-octave steps 83.0 and 90.5, and is over 64 so it settles
    // to the moving size; 30.5 px settles to 30 px.
    for (size, settled) in [(87.0, false), (87.0, true), (30.5, false), (30.5, true)] {
        let raster = glyph_px(size, 1.0, settled);
        assert!(raster < size, "{size} rasters at {raster}");
        let hand = f32::from(scaled(&t.layout(HAND_FACE, line, raster), size).width);
        let measured = m.line_width(line, size, FontFamily::Hand);
        assert!(
            (hand - measured).abs() <= 0.5,
            "Hand at {size} from {raster}: scaled {hand}, measured {measured}"
        );
        let inter = f32::from(scaled(&t.layout(PLAIN_FACE, line, raster), size).width);
        let exact = t.shaped(PLAIN_FACE, line, size);
        assert!(
            (inter - exact).abs() <= 0.5,
            "Inter at {size} from {raster}: scaled {inter}, shaped at size {exact}"
        );
        // Not a check: Inter kerns and the measure does not, so print how far apart they are.
        let measured = m.line_width(line, size, FontFamily::Normal);
        let gap = (measured - inter) / inter * 100.0;
        println!("Inter gap at {size}: measured {measured:.2}, scaled {inter:.2}, gap {gap:+.1}%");
    }
    // A line with few kerning pairs, so the gap above can be told apart from kerning.
    for size in [87.0, 30.5] {
        let plain = "hello world";
        let measured = m.line_width(plain, size, FontFamily::Normal);
        let shaped = t.shaped(PLAIN_FACE, plain, size);
        let gap = (measured - shaped) / shaped * 100.0;
        println!(
            "Inter gap for {plain:?} at {size}: measured {measured:.2}, shaped {shaped:.2}, gap {gap:+.1}%"
        );
    }
}

fn an_on_step_label_keeps_the_shaped_layout(t: &Text) {
    let size = 64.0;
    assert_eq!(
        glyph_px(size, 1.0, false),
        size,
        "64 px is an eighth-octave step"
    );
    for face in [HAND_FACE, PLAIN_FACE] {
        let shaped = t.layout(face, "AVATAR Tower", size);
        let same = scaled(&shaped, size);
        assert_eq!(
            (same.width, same.ascent, same.descent),
            (shaped.width, shaped.ascent, shaped.descent),
            "{face}"
        );
        let pos = |l: &LineLayout| -> Vec<_> {
            l.runs
                .iter()
                .flat_map(|r| &r.glyphs)
                .map(|g| g.position)
                .collect()
        };
        assert_eq!(
            pos(&same),
            pos(&shaped),
            "{face}: baseline and positions as GPUI paints them"
        );
    }
}

/// How far a line may paint from its reference width and still count as painted in the
/// reference font.
const SAME_FONT: f32 = 0.01;

/// Run by hand, never by CI, since it needs this machine's own fallback fonts:
/// `cargo test -p placemat-app --test platform_text -- --ignored a_line_in_a_fallback_font`.
/// Prints every reference line's measured width beside the one this machine shapes, and fails
/// when a gap passes the tolerance, when no font here has a line's glyphs, or when no line
/// paints as in the reference fonts.
fn a_line_in_a_fallback_font_paints_near_its_measured_width(t: &Text) {
    let mut wrong = Vec::new();
    let mut in_reference = 0;
    for (script, line, reference) in painted::PAINTED {
        let layout = t.layout(HAND_FACE, line, 20.0);
        let shaped = f32::from(layout.width);
        let measured = BundledMeasure.line_width(line, 20.0, FontFamily::Hand);
        let gap = measured / shaped - 1.0;
        let mut said = format!(
            "{script} {line:?}: measured {measured:.1}, shaped {shaped:.1}, gap {:+.0}%",
            gap * 100.0
        );
        if (shaped / reference - 1.0).abs() <= SAME_FONT {
            in_reference += 1;
        } else {
            said += &format!(", {reference} in the reference font");
        }
        println!("{said}");
        let mut glyphs = layout.runs.iter().flat_map(|r| r.glyphs.iter());
        if glyphs.any(|g| g.id.0 == 0) {
            wrong.push(format!("no font here has every glyph: {said}"));
        } else if gap.abs() > painted::TOLERANCE {
            wrong.push(said);
        }
    }
    println!(
        "{in_reference} of {} lines paint as in the reference fonts",
        painted::PAINTED.len()
    );
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(in_reference > 0, "no reference font was found here");
}

/// Labels as people write them on a board: ASCII, single spaces.
const ORDINARY: [&str; 30] = [
    "Payment gateway",
    "Validates the token",
    "Customer database",
    "Validates Validated",
    "Authentication Authorization service",
    "The quick brown fox jumps over the lazy dog",
    "AVATAR Tower WAVE Toyota Yvonne Wolf Tylko",
    "Validates the token\nthen refreshes the user session",
    "Order service",
    "User clicks sign in",
    "Send confirmation email",
    "Is the cart empty?",
    "Message queue (Kafka)",
    "Load balancer",
    "Retry with exponential backoff",
    "Write to the outbox table",
    "Read replica",
    "Cache miss: fetch from origin",
    "Notify the on-call engineer",
    "Background worker pool",
    "Validates the request, then writes it to the outbox table",
    "Start",
    "Third-party identity provider",
    "Does the user have permission?",
    "Store session in Redis",
    "Front end",
    "API gateway / rate limiter",
    "Generate monthly invoice",
    "Search index",
    "Deploy to staging",
];

/// The label font's size, in world units.
const LABEL_SIZE: f32 = 20.0;

/// The range, in device pixels, from which the editor must show core's rows. Not to be moved to
/// make a system pass.
const HELD_FROM: f32 = 1.0;

/// A kind of box, and how to make an element of it.
type Shape = (&'static str, fn(Boxed) -> Kind);

/// A textarea set up and boxed as the board's label editor is.
struct Host {
    input: Entity<TextareaState>,
    width: f32,
    font_px: f32,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(
            div()
                .absolute()
                .left(px(33.37))
                .top(px(21.21))
                .w(px(self.width))
                .font_family(HAND_FACE)
                .text_size(px(self.font_px))
                .line_height(px(self.font_px * 1.25))
                .child(Textarea::new(&self.input)),
        )
    }
}

/// Whether an ordinary label may break before byte `i`: after a space or a hyphen, and never
/// before a space or a slash.
fn breaks_at(line: &str, i: usize) -> bool {
    let b = line.as_bytes();
    i == b.len() || (matches!(b[i - 1], b' ' | b'-') && !matches!(b[i], b' ' | b'/'))
}

/// How many world units the editor's width can vary by and still give `rows`: from the widest
/// row with its trailing spaces to the narrowest row with what follows it. Not positive when no
/// width gives them.
fn range(text: &str, rows: &[String]) -> f32 {
    let width = |s: &str| BundledMeasure.line_width(s, LABEL_SIZE, FontFamily::Hand);
    let (mut low, mut high) = (0.0_f32, f32::INFINITY);
    let mut rows = rows.iter();
    for line in text.split('\n') {
        let mut at = 0;
        while at < line.len() {
            let row = rows.next().unwrap();
            assert!(line[at..].starts_with(row.as_str()), "{row:?} in {line:?}");
            let after = &line[at + row.len()..];
            let end = line.len() - after.trim_start_matches(' ').len();
            low = low.max(width(&line[at..end]));
            if end < line.len() {
                let next = if breaks_at(line, end) {
                    (end + 1..=line.len())
                        .find(|i| breaks_at(line, *i))
                        .unwrap()
                } else {
                    end + 1
                };
                high = high.min(width(&line[at..next]));
            }
            at = end;
        }
    }
    assert!(rows.next().is_none(), "more rows than {text:?} has");
    high - low
}

/// The rows the real textarea gives `text` in a box `width` px wide, without trailing spaces.
fn editor_rows(
    cx: &mut HeadlessAppContext,
    window: AnyWindowHandle,
    text: &str,
    width: f32,
    font_px: f32,
) -> Vec<String> {
    cx.update_window(window, |root, window, cx| {
        let host = root.downcast::<Host>().unwrap();
        let input = host.update(cx, |h, cx| {
            (h.width, h.font_px) = (width, font_px);
            cx.notify();
            h.input.clone()
        });
        input.update(cx, |s, cx| {
            if s.value() != text {
                s.set_value(text.to_owned(), window, cx);
            }
        });
        for _ in 0..2 {
            window.draw(cx).clear(cx);
        }
        kit_rows(input.read(cx))
            .iter()
            .map(|r| r.trim_end_matches(' ').to_owned())
            .collect()
    })
    .unwrap()
}

/// gpui rounds the box to a whole device pixel, half a pixel at most off the middle of the
/// range, so a range of one pixel or more must give core's rows. A smaller one is printed.
fn an_ordinary_label_wraps_in_the_editor_as_in_core(t: &Text) {
    let mut cx = HeadlessAppContext::new(Arc::clone(&t.platform));
    cx.update(gpui_kit::component::init);
    let window: AnyWindowHandle = cx
        .open_window(size(px(3000.0), px(3000.0)), |window, cx| {
            let input = cx.new(|cx| {
                let mut s = TextareaState::new(window, cx).auto_grow(1, 4096);
                s.set_soft_wrap(true, window, cx);
                s.set_wrapping_indent(WrappingIndent::None, window, cx);
                s
            });
            cx.new(|_| Host {
                input,
                width: 100.0,
                font_px: LABEL_SIZE,
            })
        })
        .unwrap()
        .into();
    let shapes: [Shape; 3] = [
        ("rect", Kind::Rect),
        ("ellipse", Kind::Ellipse),
        ("diamond", Kind::Diamond),
    ];
    let (mut held, mut widest, mut wrong) = (0, 0.0_f32, Vec::new());
    for (scale, step) in [(1.0_f32, 20), (2.0, 40)] {
        cx.simulate_window_scale_factor_change(window, scale);
        cx.run_until_parked();
        for (name, kind) in shapes {
            for (text, w) in ORDINARY
                .iter()
                .flat_map(|t| (60..=400).step_by(step).map(move |w| (*t, w)))
            {
                let shape = Element::new(
                    ElementId::new("s1").unwrap(),
                    Seed::new(1).unwrap(),
                    ZKey::new("a1").unwrap(),
                    kind(Boxed::new(Point::new(0, 0), Size::new(w, 100))),
                );
                let Some(label) = wrapped_label(&shape, text, &BundledMeasure) else {
                    continue;
                };
                let core: Vec<String> = label.rows.iter().map(|r| r.text.clone()).collect();
                let range = range(text, &core);
                assert_eq!(range > 0.0, label.matches, "{name} {w} {text:?}: {range}");
                for zoom in [0.5_f32, 1.0, 1.5, 4.0] {
                    let font_px = LABEL_SIZE * zoom;
                    let width = wrap_box_px(label.width, font_px, LABEL_SIZE);
                    let editor = editor_rows(&mut cx, window, text, width, font_px);
                    let device = range * zoom * scale;
                    let said = format!(
                        "{name} {w}, zoom {zoom}, scale {scale}, range {device:.2} device px: core {core:?}, editor {editor:?}"
                    );
                    if label.matches && editor != core {
                        widest = widest.max(device);
                    }
                    if editor.len() > core.len() {
                        wrong.push(format!("more rows than core: {said}"));
                    } else if device >= HELD_FROM {
                        held += 1;
                        if editor != core {
                            wrong.push(said);
                        }
                    } else if label.matches && editor != core {
                        println!("under a device pixel: {said}");
                    }
                }
            }
        }
    }
    println!("{held} layouts held to core's rows; widest differing range {widest:.2} device px");
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
    assert!(held > 5_000, "only {held} layouts were held to core's rows");
}

/// A row as the painter's helper laid it out, and what the platform was handed for it.
struct Shaped {
    laid: LineLayout,
    handed: String,
    raw: Arc<LineLayout>,
}

fn one_run(text: &str, face: &'static str) -> TextRun {
    TextRun {
        len: text.len(),
        font: font(face),
        color: Hsla::default(),
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

/// `line` in `face`, through the painter's helper and the platform. Fails when no font here has
/// one of its letters, since where a hollow box sits says nothing.
fn shaped_in(t: &Text, face: &'static str, line: &LabelLine, frame: Option<Frame>) -> Shaped {
    let system = WindowTextSystem::new(Arc::clone(&t.text));
    let handed = RefCell::new(None);
    let laid = shape_row(
        line,
        frame,
        &[one_run(&line.text, face)],
        LABEL_SIZE,
        |text, runs| {
            let raw = Arc::clone(&system.shape_line(text.clone(), px(LABEL_SIZE), runs, None));
            *handed.borrow_mut() = Some((text.to_string(), Arc::clone(&raw)));
            raw
        },
    );
    let (handed, raw) = handed.into_inner().unwrap();
    for g in laid.runs.iter().flat_map(|r| &r.glyphs) {
        let rest = line.text.get(g.index..).unwrap_or_default();
        assert!(
            g.id.0 != 0,
            "no font on this system has the start of {rest:?}"
        );
    }
    Shaped { laid, handed, raw }
}

/// The least and the greatest left edge among the glyphs of the bytes `at`.
fn edges(layout: &LineLayout, at: &Range<usize>) -> (f32, f32) {
    let glyphs = layout.runs.iter().flat_map(|r| &r.glyphs);
    let xs = glyphs
        .filter(|g| at.contains(&g.index))
        .map(|g| f32::from(g.position.x));
    xs.fold((f32::INFINITY, f32::NEG_INFINITY), |(low, high), x| {
        (low.min(x), high.max(x))
    })
}

/// Holds `line`, framed as the painter frames it, to showing the word `left` wholly left of the
/// word `right`, in both faces. Where the words sit is printed first, with the frame and
/// without it, so that a run's log tells what this system does by itself.
fn shows_in_order(t: &Text, line: &LabelLine, frame: Option<Frame>, left: &str, right: &str) {
    let at = |word: &str| {
        let start = line.text.find(word).unwrap();
        start..start + word.len()
    };
    let (left_at, right_at) = (at(left), at(right));
    let mut wrong = Vec::new();
    for face in [HAND_FACE, PLAIN_FACE] {
        for (how, frame) in [("framed", frame), ("as it is", None)] {
            let row = shaped_in(t, face, line, frame);
            let (l, r) = (edges(&row.laid, &left_at), edges(&row.laid, &right_at));
            let in_order = l.1 < r.0;
            let lost = glyph_count(&row.raw) - glyph_count(&row.laid);
            let said = format!(
                "{face}, {how} ({frame:?}), {:?}: {left:?} at {:.1}..{:.1}, {right:?} at {:.1}..{:.1}, width {:.2}, {lost} mark glyphs, {}",
                line.text,
                l.0,
                l.1,
                r.0,
                r.1,
                f32::from(row.laid.width),
                if in_order { "in order" } else { "OUT OF ORDER" },
            );
            println!("{said}");
            if how == "framed" && !in_order {
                wrong.push(said);
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

fn glyph_count(layout: &LineLayout) -> usize {
    layout.runs.iter().map(|r| r.glyphs.len()).sum()
}

/// A rectangle `w` wide and 100 high at (200, 200), labelled `label`.
fn labelled(w: i32, label: &str) -> Element {
    let mut body = Boxed::new(Point::new(200, 200), Size::new(w, 100));
    body.label = Some(label.to_owned());
    Element::new(
        ElementId::new("s1").unwrap(),
        Seed::new(1).unwrap(),
        ZKey::new("a1").unwrap(),
        Kind::Rect(body),
    )
}

/// The rows of `text` in a rectangle `w` wide, and which of the later ones starts with `word`
/// and has more after it; None when none does.
fn rows_before(text: &str, word: &str, w: i32) -> Option<(Vec<LabelLine>, usize)> {
    let rows = wrapped_label(&labelled(w, text), text, &BundledMeasure)?.rows;
    let starts = |r: &LabelLine| {
        let after = r.text.strip_prefix(word);
        r.continues && after.is_some_and(|rest| !rest.trim().is_empty())
    };
    let at = rows.iter().position(starts)?;
    Some((rows, at))
}

/// `rows_before` in the narrowest rectangle that gives such a row.
fn wrapped_before(text: &str, word: &str) -> (Vec<LabelLine>, usize) {
    let found = (60..=400)
        .step_by(10)
        .find_map(|w| rows_before(text, word, w));
    found.unwrap_or_else(|| panic!("no width breaks {text:?} before {word:?}"))
}

fn a_row_reads_from_the_right_in_a_hebrew_paragraph(t: &Text) {
    let (rows, at) = wrapped_before("מסד הנתונים הראשי paypal שולח הודעה", "paypal");
    shows_in_order(t, &rows[at], frames(&rows)[at], "שולח", "paypal");
}

fn a_row_reads_from_the_left_in_an_english_paragraph(t: &Text) {
    let (rows, at) = wrapped_before("Payment gateway sends הודעה to paypal", "הודעה");
    shows_in_order(t, &rows[at], frames(&rows)[at], "הודעה", "to");
}

fn a_row_reads_from_the_right_when_hebrew_comes_before_english(t: &Text) {
    let line = LabelLine::new("שלום עולם paypal");
    let frame = frames(std::slice::from_ref(&line))[0];
    shows_in_order(t, &line, frame, "paypal", "שלום");
}

/// How far a glyph or a line's end may move when its row is framed.
const MOVED: f32 = 0.01;

/// Holds `text` in `frame` to the layout it has without one: fonts, glyphs, indices, length,
/// places, width, ascent and descent. Only for a text the system reads in the frame's direction
/// by itself, and with a space, whose font the marks share: without one they can change the
/// ascent and descent.
fn lies_as_bare(t: &Text, text: &str, frame: Frame) {
    let line = LabelLine::new(text);
    for face in [HAND_FACE, PLAIN_FACE] {
        let bare = shaped_in(t, face, &line, None);
        let framed = shaped_in(t, face, &line, Some(frame));
        assert_eq!(bare.handed, text, "{face}: the bare row is not bare");
        assert_ne!(framed.handed, text, "{face}: no frame was put around it");
        let glyphs = |l: &LineLayout| -> Vec<(FontId, GlyphId, usize)> {
            let of = |r: &gpui_kit::ShapedRun| {
                let id = r.font_id;
                r.glyphs
                    .iter()
                    .map(move |g| (id, g.id, g.index))
                    .collect::<Vec<_>>()
            };
            l.runs.iter().flat_map(of).collect()
        };
        let places = |l: &LineLayout| -> Vec<f32> {
            let glyphs = l.runs.iter().flat_map(|r| &r.glyphs);
            let xs = glyphs.map(|g| f32::from(g.position.x));
            let ends = [l.width, l.ascent, l.descent].map(f32::from);
            xs.chain(ends).collect()
        };
        let (was, is) = (places(&bare.laid), places(&framed.laid));
        println!("{face}, {frame:?}, {text:?}: bare {was:.2?}, framed {is:.2?}");
        assert_eq!(glyphs(&framed.laid), glyphs(&bare.laid), "{face} {text:?}");
        assert_eq!(framed.laid.len, text.len(), "{face} {text:?}");
        assert!(
            was.iter().zip(&is).all(|(a, b)| (a - b).abs() <= MOVED),
            "{face} {text:?}: glyphs, the width, the ascent or the descent moved"
        );
    }
}

fn a_row_in_a_frame_keeps_its_joined_arabic_letters(t: &Text) {
    lies_as_bare(t, "مرحبا بالعالم", Frame::RightToLeft);
}

fn a_row_in_a_frame_lies_as_it_does_bare(t: &Text) {
    lies_as_bare(t, "שלום עולם", Frame::RightToLeft);
    lies_as_bare(t, "to paypal הודעה now", Frame::LeftToRight);
}

/// How wide the boxes on the canvas are, for two rows or more.
const BOX_W: i32 = 200;

/// The left and the right end, in the window, of the wave the canvas draws under the lookalike
/// word of `label`. The window's corner is the world's origin, at zoom 1.
fn wave_on_the_canvas(t: &Text, label: &str) -> (f32, f32) {
    let mut cx = HeadlessAppContext::new(Arc::clone(&t.platform));
    cx.update(|cx| {
        theme::init_kit(cx);
        theme::install(cx);
        viewer::init(cx);
    });
    let mut board = Board::new();
    board.insert(labelled(BOX_W, label)).unwrap();
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("t.board");
    std::fs::write(&path, write(&board).unwrap()).unwrap();
    let opened = open_board(path, Arc::new(BundledMeasure)).unwrap();
    let editor =
        cx.update(|cx| cx.new(|cx| BoardEditor::new(opened, Arc::new(BundledMeasure), cx)));
    let shown = editor.clone();
    let window: AnyWindowHandle = cx
        .open_window(size(px(1000.0), px(800.0)), |_, _| shown)
        .unwrap()
        .into();
    cx.update_window(window, |_, window, cx| {
        let camera = Camera::new((0.0, 0.0), 1.0);
        editor.update(cx, |e, cx| e.set_camera(camera, cx));
        window.draw(cx).clear(cx);
        let waves = window.painted_underlines();
        let [wave] = waves.as_slice() else {
            panic!("{} waves for one word in {label:?}", waves.len());
        };
        let (left, scale) = (wave.bounds.origin.x, window.scale_factor());
        let ends = (left, left + wave.bounds.size.width);
        (ends.0.as_f32() / scale, ends.1.as_f32() / scale)
    })
    .unwrap()
}

/// The canvas marks a word where its row's own glyphs put it, so the wave shows both which way
/// the row was shaped and that its indices fit the text. The marked word ends each row below at
/// the right, and would be at the left if the row were shaped as it is.
fn a_row_on_the_canvas_has_its_wave_under_the_framed_word(t: &Text) {
    let mut wrong = Vec::new();
    for (label, word) in [
        ("מסד הנתונים הראשי p\u{430}ypal שולח הודעה", "p\u{430}ypal"),
        ("Gateway sends הודעה to p\u{430}ypal", "הודעה"),
    ] {
        let (rows, at) = rows_before(label, word, BOX_W).unwrap();
        let row = &rows[at];
        let laid = shaped_in(t, HAND_FACE, row, frames(&rows)[at]).laid;
        let marked = row.lookalike.first().unwrap();
        let width = f32::from(laid.width);
        let start = 200.0 + BOX_W as f32 / 2.0 - width / 2.0;
        let want = (start + edges(&laid, marked).0, start + width);
        let (left, right) = wave_on_the_canvas(t, label);
        println!(
            "{:?}: wave at {left:.1}..{right:.1}, want {:.1}..{:.1}",
            row.text, want.0, want.1
        );
        let off = (left - want.0).abs().max((right - want.1).abs());
        if off > 1.5 {
            wrong.push(format!("{label:?}: the wave is {off:.1} px off its word"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

fn a_row_of_ascii_or_with_a_tag_is_shaped_as_it_is(t: &Text) {
    let lines = ["Payment gateway", "שלום \u{202E}paypal"].map(LabelLine::new);
    for (line, frame) in lines.iter().zip(frames(&lines)) {
        let row = shaped_in(t, HAND_FACE, line, frame);
        assert_eq!(row.handed, line.text, "handed on changed");
        assert_eq!(
            glyph_count(&row.raw),
            glyph_count(&row.laid),
            "{:?} lost glyphs",
            line.text
        );
    }
}

/// Not a check: prints, per bundled face, the platform's ascent and descent beside the face's
/// hhea, OS/2 typo and win metrics, and each sample's measured width beside its summed hmtx
/// advances. Runs only under `--ignored`.
fn export_metrics(t: &Text) {
    const SAMPLES: [&str; 4] = [
        "The quick brown fox jumps over the lazy dog 0123456789",
        "Ærøskøbing café naïve",
        "Γειά σου κόσμε",
        "Привет, мир",
    ];
    let m = BundledMeasure;
    let faces = [
        (HAND_FACE, FontFamily::Hand, HAND_TTF),
        (PLAIN_FACE, FontFamily::Normal, FONTS[0]),
    ];
    for (face, family, ttf) in faces {
        let f = ttf_parser::Face::parse(ttf, 0).unwrap();
        let os2 = f.tables().os2.unwrap();
        let upem = f32::from(f.units_per_em());
        for size in [20.0_f32, 87.0] {
            let l = t.layout(face, "Hxg", size);
            let em = |v: i16| f32::from(v) * size / upem;
            println!(
                "{face} {size}: platform {:.3} {:.3} | ascender {:.3} {:.3} | typo {:.3} {:.3} gap {:.3} | win {:.3} {:.3}",
                f32::from(l.ascent),
                f32::from(l.descent),
                em(f.ascender()),
                -em(f.descender()),
                em(os2.typographic_ascender()),
                -em(os2.typographic_descender()),
                em(f.line_gap()),
                em(os2.windows_ascender()),
                em(os2.windows_descender()),
            );
        }
        for line in SAMPLES {
            let hmtx: f32 = line
                .chars()
                .map(|c| {
                    f.glyph_index(c)
                        .filter(|g| g.0 != 0)
                        .and_then(|g| f.glyph_hor_advance(g))
                        .map_or(20.0, |a| f32::from(a) * 20.0 / upem)
                })
                .sum();
            let measured = m.line_width(line, 20.0, family);
            let gap = (measured - hmtx) / hmtx * 100.0;
            println!("{face} {line:?}: measured {measured:.3} hmtx {hmtx:.3} gap {gap:+.2}%");
        }
    }
}

/// A check, and whether libtest would mark it `#[ignore]`.
type Check = (&'static str, fn(&Text), bool);

const CHECKS: [Check; 14] = [
    (
        "the_bundled_hand_font_registers_under_its_family_name",
        the_bundled_hand_font_registers_under_its_family_name,
        false,
    ),
    (
        "hand_measures_apart_from_normal_and_as_wide_as_it_shapes",
        hand_measures_apart_from_normal_and_as_wide_as_it_shapes,
        false,
    ),
    (
        "a_label_scaled_from_its_raster_size_spans_its_measured_width",
        a_label_scaled_from_its_raster_size_spans_its_measured_width,
        false,
    ),
    (
        "an_on_step_label_keeps_the_shaped_layout",
        an_on_step_label_keeps_the_shaped_layout,
        false,
    ),
    (
        "an_ordinary_label_wraps_in_the_editor_as_in_core",
        an_ordinary_label_wraps_in_the_editor_as_in_core,
        false,
    ),
    (
        "a_row_reads_from_the_right_in_a_hebrew_paragraph",
        a_row_reads_from_the_right_in_a_hebrew_paragraph,
        false,
    ),
    (
        "a_row_reads_from_the_left_in_an_english_paragraph",
        a_row_reads_from_the_left_in_an_english_paragraph,
        false,
    ),
    (
        "a_row_reads_from_the_right_when_hebrew_comes_before_english",
        a_row_reads_from_the_right_when_hebrew_comes_before_english,
        false,
    ),
    (
        "a_row_in_a_frame_keeps_its_joined_arabic_letters",
        a_row_in_a_frame_keeps_its_joined_arabic_letters,
        false,
    ),
    (
        "a_row_in_a_frame_lies_as_it_does_bare",
        a_row_in_a_frame_lies_as_it_does_bare,
        false,
    ),
    (
        "a_row_on_the_canvas_has_its_wave_under_the_framed_word",
        a_row_on_the_canvas_has_its_wave_under_the_framed_word,
        false,
    ),
    (
        "a_row_of_ascii_or_with_a_tag_is_shaped_as_it_is",
        a_row_of_ascii_or_with_a_tag_is_shaped_as_it_is,
        false,
    ),
    (
        "a_line_in_a_fallback_font_paints_near_its_measured_width",
        a_line_in_a_fallback_font_paints_near_its_measured_width,
        true,
    ),
    ("export_metrics", export_metrics, true),
];

/// The subset of libtest's arguments this binary honours; the rest are accepted and ignored.
#[derive(Default)]
struct Args {
    filters: Vec<String>,
    skips: Vec<String>,
    ignored: bool,
    include_ignored: bool,
    list: bool,
}

impl Args {
    fn parse(mut args: impl Iterator<Item = String>) -> Self {
        // libtest options that take a value, so the value is not read as a name filter.
        const VALUED: [&str; 6] = [
            "--test-threads",
            "--format",
            "--color",
            "--logfile",
            "--shuffle-seed",
            "-Z",
        ];
        let mut a = Args::default();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--skip" => a.skips.extend(args.next()),
                "--ignored" => a.ignored = true,
                "--include-ignored" => a.include_ignored = true,
                "--list" => a.list = true,
                v if VALUED.contains(&v) => {
                    args.next();
                }
                v => match v.strip_prefix("--skip=") {
                    Some(skip) => a.skips.push(skip.to_owned()),
                    None if v.starts_with('-') => {}
                    None => a.filters.push(arg),
                },
            }
        }
        a
    }

    fn selects(&self, name: &str, ignored: bool) -> bool {
        let by_name = (self.filters.is_empty() || self.filters.iter().any(|f| name.contains(f)))
            && !self.skips.iter().any(|s| name.contains(s));
        let by_ignore = self.include_ignored || ignored == self.ignored;
        by_name && by_ignore
    }
}

fn main() {
    let args = Args::parse(std::env::args().skip(1));
    if args.list {
        for (name, _, _) in CHECKS {
            println!("{name}: test");
        }
        return;
    }
    let chosen: Vec<_> = CHECKS
        .into_iter()
        .filter(|(name, _, ignored)| args.selects(name, *ignored))
        .collect();
    let (mut passed, mut failed) = (0, Vec::new());
    if !chosen.is_empty() {
        let platform = gpui_kit::platform::current_platform(false);
        let text = Text::new(platform.text_system());
        for (name, check, _) in &chosen {
            println!("test {name} ...");
            // The rest still runs, so one log shows every difference a platform has.
            if catch_unwind(AssertUnwindSafe(|| check(&text))).is_ok() {
                println!("test {name} ... ok");
                passed += 1;
            } else {
                println!("test {name} ... FAILED");
                failed.push(*name);
            }
        }
    }
    let skipped = CHECKS.len() - chosen.len();
    assert!(
        failed.is_empty(),
        "\ntest result: FAILED. {passed} passed; {} failed: {}; {skipped} filtered out",
        failed.len(),
        failed.join(", ")
    );
    println!("\ntest result: ok. {passed} passed; 0 failed; {skipped} filtered out");
}
