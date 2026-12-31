//! The bundled fonts in the platform's own text system: the hand face registers, and it shapes
//! Hand as wide as core measures it. Runs without the default harness so the platform is built
//! once on the main thread (macOS requires it) and windowed as production builds it (Windows'
//! headless platform has no real text system). Takes libtest's name filters, `--skip`,
//! `--ignored`, `--include-ignored` and `--list`; any failing check panics.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::borrow::Cow;
use std::sync::Arc;

use gpui_kit::{FontRun, LineLayout, PlatformTextSystem, TextSystem, font, px};
use placemat_app::theme::FONTS;
use placemat_app::viewer::glyphs::scaled;
use placemat_app::viewer::measure::{Faces, HAND_FACE, PLAIN_FACE};
use placemat_core::board::FontFamily;
use placemat_core::font::{BundledMeasure, HAND_TTF};
use placemat_core::scene::{TextMeasure, glyph_px};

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

const CHECKS: [Check; 6] = [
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
    let mut passed = 0;
    if !chosen.is_empty() {
        let platform = gpui_kit::platform::current_platform(false);
        let text = Text::new(platform.text_system());
        for (name, check, _) in &chosen {
            println!("test {name} ...");
            check(&text);
            println!("test {name} ... ok");
            passed += 1;
        }
    }
    let skipped = CHECKS.len() - chosen.len();
    println!("\ntest result: ok. {passed} passed; 0 failed; {skipped} filtered out");
}
