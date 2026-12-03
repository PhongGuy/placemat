//! The bundled fonts in the platform's own text system: the hand face registers, and Hand
//! measures as wide as it shapes. Runs without the default harness so the platform is built
//! once on the main thread (macOS requires it) and windowed as production builds it (Windows'
//! headless platform has no real text system). Takes libtest's name filters, `--skip`,
//! `--ignored`, `--include-ignored` and `--list`; any failing check panics.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::borrow::Cow;
use std::sync::Arc;

use gpui_kit::{FontRun, PlatformTextSystem, TextSystem, font, px};
use placemat_app::theme::FONTS;
use placemat_app::viewer::measure::{Faces, GpuiMeasure, HAND_FACE};
use placemat_core::board::FontFamily;
use placemat_core::font::HAND_TTF;
use placemat_core::scene::TextMeasure;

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

    fn measure(&self) -> GpuiMeasure {
        let faces = Faces::from_names(&self.text.all_font_names());
        GpuiMeasure::new(Arc::clone(&self.text), faces)
    }

    /// The width the platform shapes `line` to in `face`, as the painter would.
    fn shaped(&self, face: &str, line: &str, size: f32) -> f32 {
        let font_id = self.platform.font_id(&font(face.to_owned())).unwrap();
        let runs = [FontRun {
            len: line.len(),
            font_id,
        }];
        f32::from(self.platform.layout_line(line, px(size), &runs).width)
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
    let m = t.measure();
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

fn a_char_the_hand_face_lacks_counts_one_em(t: &Text) {
    let m = t.measure();
    assert_eq!(m.line_width("漢", 20.0, FontFamily::Hand), 20.0, "CJK");
    assert_eq!(
        m.line_width("\u{3A9}", 20.0, FontFamily::Hand),
        20.0,
        "Omega"
    );
}

/// Not a check: the measure-versus-paint gap for scripts the hand face lacks and for a
/// decomposed accent, for the research note. Runs only under `--ignored`.
fn fallback_gap(t: &Text) {
    let m = t.measure();
    for line in ["漢字のラベル", "مرحبا بالعالم", "e\u{301}te\u{301}", "été"] {
        let measured = m.line_width(line, 20.0, FontFamily::Hand);
        let painted = t.shaped(HAND_FACE, line, 20.0);
        let gap = (measured - painted) / painted * 100.0;
        println!("{line:?}: measured {measured:.2}, shaped {painted:.2}, gap {gap:+.1}%");
    }
}

/// A check, and whether libtest would mark it `#[ignore]`.
type Check = (&'static str, fn(&Text), bool);

const CHECKS: [Check; 4] = [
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
        "a_char_the_hand_face_lacks_counts_one_em",
        a_char_the_hand_face_lacks_counts_one_em,
        false,
    ),
    ("fallback_gap", fallback_gap, true),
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
