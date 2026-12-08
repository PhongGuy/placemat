//! A committed hash of every canonical element's ops: a roughr, rand or sanitisation change fails it.

use std::fmt::Write as _;
use std::path::Path;

use placemat_core::board::load;
use placemat_core::scene::{Geometry, Op, Scene, SetKind};

use crate::board_util::fixture;
use crate::util::{STUB, everything};

pub(crate) const BOARDS: [&str; 12] = [
    "arrow", "diamond", "ellipse", "empty", "escapes", "freedraw", "heads", "line", "pen", "rect",
    "text", "unknown",
];

/// FNV-1a 64: no toolchain or dependency update can change its output.
fn fnv(h: u64, bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(h, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3))
}

/// The bytes an op value hashes as: its f32 bits when it is a widened f32, so every row hashed
/// before ops were f64 keeps its hash, and its f64 bits otherwise.
fn value_bytes(v: f64) -> Vec<u8> {
    let narrow = v as f32;
    if f64::from(narrow) == v {
        narrow.to_bits().to_le_bytes().to_vec()
    } else {
        v.to_bits().to_le_bytes().to_vec()
    }
}

fn hash(g: &Geometry) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325;
    for (pass, sets) in [(b'r', &g.rough), (b'o', &g.outline)] {
        h = fnv(h, &[pass]);
        for set in sets {
            let kind = match set.kind {
                SetKind::Stroke => b's',
                SetKind::Fill => b'f',
                SetKind::Sketch => b'k',
                SetKind::Solid => b'd',
                SetKind::Undashed => b'u',
                SetKind::Ink => b'i',
                _ => panic!("a set kind the golden hash does not know"),
            };
            h = fnv(h, &[kind]);
            // Only a set off its element origin hashes it, so every other row keeps its hash.
            if set.at != (0.0, 0.0) {
                h = fnv(h, b"@");
                h = fnv(h, &set.at.0.to_bits().to_le_bytes());
                h = fnv(h, &set.at.1.to_bits().to_le_bytes());
            }
            for op in set.ops() {
                let (tag, values) = match op {
                    Op::Move(x, y) => (b'm', vec![x, y]),
                    Op::Line(x, y) => (b'l', vec![x, y]),
                    Op::Cubic(c) => (b'c', c.to_vec()),
                    _ => panic!("an op the golden hash does not know"),
                };
                h = fnv(h, &[tag]);
                for v in values {
                    h = fnv(h, &value_bytes(v));
                }
            }
        }
    }
    fnv(h, &[u8::from(g.fallback)])
}

fn render() -> String {
    let mut out = String::new();
    for name in BOARDS {
        let board = load(fixture(&format!("canonical/{name}.board")).as_bytes())
            .unwrap()
            .board;
        for v in Scene::build(&board, &STUB).visible(everything()) {
            writeln!(out, "{name} {} {:016x}", v.id, hash(v.geometry)).unwrap();
        }
    }
    out
}

#[test]
fn the_hashed_boards_are_every_canonical_fixture() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/boards/canonical");
    let mut present: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            e.unwrap()
                .file_name()
                .to_string_lossy()
                .trim_end_matches(".board")
                .to_owned()
        })
        .collect();
    present.sort();
    assert_eq!(present, BOARDS);
}

#[test]
fn building_the_same_boards_twice_gives_identical_ops() {
    assert_eq!(render(), render(), "two builds of the same boards differ");
}

// roughr's sin and cos go through the platform libm, so the exact bits are pinned on Linux only.
#[cfg(target_os = "linux")]
#[test]
fn canonical_ops_match_the_golden_hashes() {
    use crate::util::bless_or_compare;

    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/scene/golden.txt");
    bless_or_compare(
        &path,
        &render(),
        "roughr ops changed: a roughr, rand or sanitisation change is a format event",
    );
}

#[test]
fn a_widened_f32_hashes_as_its_f32_bits_and_a_wide_value_as_its_own() {
    assert_eq!(
        value_bytes(f64::from(0.1_f32)),
        0.1_f32.to_bits().to_le_bytes().to_vec(),
        "a widened f32 keeps the hash it had as an f32"
    );
    assert_eq!(
        value_bytes(0.1),
        0.1_f64.to_bits().to_le_bytes().to_vec(),
        "a value f32 cannot hold hashes its f64 bits"
    );
}
