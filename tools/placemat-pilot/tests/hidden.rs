//! Hidden characters on a real canvas: tags in the leaf names and a painted tag background;
//! and labels that mix lookalike scripts, named and stepped to beside them.

mod common;

use common::{
    Pilot, Shot, WINDOW_W, decode, find_node, fixture, launch_with, leaves, near, node, rect,
    segment,
};
use serde_json::{Value, json};

/// The dark theme's `muted.background`.
const MUTED: [u8; 3] = [0x14, 0x14, 0x18];
/// The light theme's `muted.background`.
const MUTED_LIGHT: [u8; 3] = [0xF7, 0xF7, 0xF9];
/// How far a band pixel may stray from `muted`. The band is a solid fill, so a tight match
/// keeps glyph and emoji antialiasing that blends through `muted` out of the count.
const BAND_TOL: u8 = 1;

/// Opens the fixture headless in `appearance`, checks the tagged leaf names, then counts
/// `muted` pixels in a screenshot: a band under the tags, none under the plain text.
async fn tags_show(appearance: &str, muted: [u8; 3]) {
    let pilot = Pilot::start().await;
    let dir = tempfile::TempDir::new().unwrap();
    let mut launch = launch_with("headless", &[&fixture("hidden/labels.board")]);
    launch["appearance"] = json!(appearance);
    pilot.ok("launch", launch).await;
    let tree = pilot
        .ok("tree", json!({"wait_for": {"id": ["board"]}}))
        .await;
    let found = leaves(&tree);
    let by = |id: &str| -> &Value {
        found
            .iter()
            .find(|n| segment(n) == id)
            .copied()
            .unwrap_or_else(|| panic!("no {id}: {tree}"))
    };
    assert_eq!(by("shape-hidRlo01")["name"], json!("report<U+202E>txt.exe"));
    assert_eq!(by("shape-hidTags1")["name"], json!("<U+202E>".repeat(8)));
    assert_eq!(
        by("shape-hidText1")["name"],
        json!("مرحبا\u{200F} \u{1F3F4}\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}"),
        "marks and a well-formed flag pass through"
    );
    assert_eq!(
        by("shape-hidFam01")["name"],
        json!("\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}"),
        "a joined emoji sequence passes through"
    );
    let path = dir.path().join(format!("hidden-{appearance}.png"));
    pilot.ok("screenshot", json!({"save_to": path})).await;
    let shot = decode(&path);
    let tags = near(&shot, rect(by("shape-hidTags1")), muted, BAND_TOL);
    let plain = near(&shot, rect(by("shape-hidText1")), muted, BAND_TOL);
    let family = near(&shot, rect(by("shape-hidFam01")), muted, BAND_TOL);
    assert!(
        tags >= 500,
        "the background pass paints the tag band: {tags} muted pixels"
    );
    assert!(
        plain < 20,
        "no band where there is no tag: {plain} muted pixels"
    );
    assert!(
        family < 20,
        "no band under a joined emoji: {family} muted pixels"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn hidden_characters_show_as_tags_in_the_names_and_on_the_canvas() {
    tags_show("dark", MUTED).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn hidden_characters_show_as_tags_in_the_light_appearance() {
    tags_show("light", MUTED_LIGHT).await;
}

/// Muted pixels at the right end of the first of two lines centred in the logical box `b`:
/// the band in the last few pixels before the line's rightmost mark, the tag's closing `>`.
/// The scan takes the second quarter of the box's height, below the toolbar and above the
/// second line; `inset` keeps a shape's stroke out of it.
fn band_at_line_end(shot: &Shot, b: (f64, f64, f64, f64), inset: f64, muted: [u8; 3]) -> usize {
    let s = f64::from(shot.width) / WINDOW_W;
    let (x0, x1) = (
        ((b.0 + inset) * s) as usize,
        ((b.0 + b.2 - inset) * s) as usize,
    );
    let y0 = ((b.1 + b.3 / 4.0) * s) as usize;
    let y1 = ((b.1 + b.3 / 2.0 - 2.0) * s) as usize;
    let at = |x: usize, y: usize| {
        let i = y * shot.line + x * shot.samples;
        [shot.data[i], shot.data[i + 1], shot.data[i + 2]]
    };
    // The first line is short and the box's left edge is bare canvas on its rows, so the
    // rightmost column that differs from it is where the line's ink or band ends.
    let canvas = at(x0, y0);
    let marked =
        |x: usize| (y0..y1).any(|y| at(x, y).iter().zip(canvas).any(|(&a, b)| a.abs_diff(b) > 8));
    let end = (x0..x1)
        .rev()
        .find(|&x| marked(x))
        .expect("the first line is painted");
    let reach = (6.0 * s) as usize;
    let tail = (
        (end - reach) as f64 / s,
        y0 as f64 / s,
        reach as f64 / s,
        (y1 - y0) as f64 / s,
    );
    near(shot, tail, muted, BAND_TOL)
}

/// A tag ending the short first line of a centred label and of a right-aligned text keeps
/// its band to the end, past the alignment offset.
#[tokio::test(flavor = "multi_thread")]
async fn a_tag_ending_an_aligned_line_is_banded_to_its_end() {
    let pilot = Pilot::start().await;
    let dir = tempfile::TempDir::new().unwrap();
    let mut launch = launch_with("headless", &[&fixture("hidden/aligned.board")]);
    launch["appearance"] = json!("dark");
    pilot.ok("launch", launch).await;
    let tree = pilot
        .ok("tree", json!({"wait_for": {"id": ["board"]}}))
        .await;
    let found = leaves(&tree);
    let by = |id: &str| -> &Value {
        found
            .iter()
            .find(|n| segment(n) == id)
            .copied()
            .unwrap_or_else(|| panic!("no {id}: {tree}"))
    };
    let path = dir.path().join("aligned.png");
    pilot.ok("screenshot", json!({"save_to": path})).await;
    let shot = decode(&path);
    let centred = band_at_line_end(&shot, rect(by("shape-hidCent1")), 8.0, MUTED);
    let right = band_at_line_end(&shot, rect(by("shape-hidRght1")), 0.0, MUTED);
    assert!(
        centred >= 10,
        "the centred label's tag is banded to its end: {centred} muted pixels"
    );
    assert!(
        right >= 10,
        "the right-aligned text's tag is banded to its end: {right} muted pixels"
    );
}

/// The centre of a logical rectangle.
fn centre(r: (f64, f64, f64, f64)) -> (f64, f64) {
    (r.0 + r.2 / 2.0, r.1 + r.3 / 2.0)
}

/// The banner counts the fixture's two tagged labels; Show selects and centres the first and
/// Next the second; Dismiss hides it, and a reload of the file brings it back.
#[tokio::test(flavor = "multi_thread")]
async fn the_banner_counts_steps_to_and_forgets_hidden_labels() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("labels.board");
    std::fs::copy(fixture("hidden/labels.board"), &path).unwrap();
    let pilot = Pilot::start().await;
    pilot.ok("launch", launch_with("headless", &[&path])).await;
    let tree = pilot
        .ok("tree", json!({"wait_for": {"id": ["board-hidden"]}}))
        .await;
    assert_eq!(
        node(&tree, "board-hidden")["name"],
        json!("2 labels hold hidden characters, shown as <U+...> tags."),
        "{tree}"
    );
    assert_eq!(node(&tree, "board-hidden-next")["name"], json!("Show"));
    let before = rect(node(&tree, "shape-hidRlo01"));

    pilot
        .ok("click", json!({"target": {"id": ["board-hidden-next"]}}))
        .await;
    let tree = pilot.ok("tree", json!({})).await;
    assert_eq!(selected(&tree), ["shape-hidRlo01"], "{tree}");
    assert_eq!(
        node(&tree, "board-hidden-next")["name"],
        json!("Next (1 of 2)")
    );
    let after = rect(node(&tree, "shape-hidRlo01"));
    assert_ne!(before, after, "the camera moved to the label");
    let (shape, canvas) = (centre(after), centre(rect(node(&tree, "board"))));
    assert!(
        (shape.0 - canvas.0).abs() < 4.0 && (shape.1 - canvas.1).abs() < 4.0,
        "the label is centred: {shape:?} vs {canvas:?}"
    );

    pilot
        .ok("click", json!({"target": {"id": ["board-hidden-next"]}}))
        .await;
    let tree = pilot.ok("tree", json!({})).await;
    assert_eq!(selected(&tree), ["shape-hidTags1"], "{tree}");
    assert_eq!(
        node(&tree, "board-hidden-next")["name"],
        json!("Next (2 of 2)")
    );

    pilot
        .ok("click", json!({"target": {"id": ["board-hidden-dismiss"]}}))
        .await;
    let tree = pilot.ok("tree", json!({})).await;
    assert!(find_node(&tree, "board-hidden").is_none(), "{tree}");

    // An outside change reloads the board, which forgets the dismissal.
    let text = std::fs::read_to_string(&path).unwrap();
    let temp = path.with_extension("outside");
    std::fs::write(&temp, text.replace("at 0 600", "at 0 700")).unwrap();
    std::fs::rename(&temp, &path).unwrap();
    pilot
        .ok(
            "wait",
            json!({"target": {"id": ["board-hidden"]}, "timeout_ms": 8000}),
        )
        .await;
    let tree = pilot.ok("tree", json!({})).await;
    assert_eq!(node(&tree, "board-hidden-next")["name"], json!("Show"));
}

/// The banner counts a mixed-script label and a tagged one together and names each kind; Show
/// and Next visit both in paint order, the leaf name names the mixed scripts, and Dismiss hides
/// the banner.
#[tokio::test(flavor = "multi_thread")]
async fn the_banner_steps_through_lookalike_and_hidden_labels() {
    let pilot = Pilot::start().await;
    pilot
        .ok(
            "launch",
            launch_with("headless", &[&fixture("hidden/lookalike.board")]),
        )
        .await;
    let tree = pilot
        .ok("tree", json!({"wait_for": {"id": ["board-hidden"]}}))
        .await;
    assert_eq!(
        node(&tree, "board-hidden")["name"],
        json!(
            "1 label holds hidden characters, shown as <U+...> tags; \
             1 label mixes lookalike scripts."
        ),
        "{tree}"
    );
    assert_eq!(
        node(&tree, "shape-lkMix001")["name"],
        json!("p\u{430}ypal.com login (mixes Latin and Cyrillic in \"p\u{430}ypal\")")
    );
    assert_eq!(
        node(&tree, "shape-lkPlain1")["name"],
        json!("Hello \u{41F}\u{440}\u{438}\u{432}\u{435}\u{442}"),
        "a script per word is no finding"
    );

    let mut visited = Vec::new();
    for label in ["Next (1 of 2)", "Next (2 of 2)", "Next (1 of 2)"] {
        pilot
            .ok("click", json!({"target": {"id": ["board-hidden-next"]}}))
            .await;
        let tree = pilot.ok("tree", json!({})).await;
        assert_eq!(node(&tree, "board-hidden-next")["name"], json!(label));
        visited.push(selected(&tree).join(","));
    }
    assert_eq!(
        visited,
        ["shape-lkMix001", "shape-lkTag001", "shape-lkMix001"]
    );

    pilot
        .ok("click", json!({"target": {"id": ["board-hidden-dismiss"]}}))
        .await;
    let tree = pilot.ok("tree", json!({})).await;
    assert!(find_node(&tree, "board-hidden").is_none(), "{tree}");
}

/// The ids of the selected shapes, in tree order.
fn selected(tree: &Value) -> Vec<&str> {
    leaves(tree)
        .into_iter()
        .filter(|n| n["selected"].as_bool().unwrap_or(false))
        .map(segment)
        .collect()
}

/// A label cut from its leaf name reaches a reader whole through the description: every line,
/// joined by `\n`, with its hidden character as a tag. A short one-line label carries none.
#[tokio::test(flavor = "multi_thread")]
async fn a_cut_label_is_described_whole_and_a_short_one_not_at_all() {
    let pilot = Pilot::start().await;
    pilot
        .ok(
            "launch",
            launch_with("headless", &[&fixture("hidden/described.board")]),
        )
        .await;
    let tree = pilot
        .ok("tree", json!({"wait_for": {"id": ["board"]}}))
        .await;
    let long = node(&tree, "shape-descLong");
    let want = format!("Plan{}<U+202E>end\nOwner: ops", " step".repeat(60));
    assert_eq!(long["description"], json!(want), "{long}");
    assert!(long.get("description_cut").is_none(), "{long}");
    let short = node(&tree, "shape-descNone");
    assert!(short.get("description").is_none(), "{short}");
}

/// The dark theme's `muted.foreground`: the colour of tags and of the lookalike wave.
const MARK: [u8; 3] = [0xA1, 0xA1, 0xAA];
/// The light theme's `muted.foreground`.
const MARK_LIGHT: [u8; 3] = [0x52, 0x52, 0x5E];
/// Tight, so neutral glyph antialiasing never matches the bluish mark colour.
const MARK_TOL: u8 = 3;

/// The logical box `(x, y, w, h)` of what is painted on the one line centred in the logical
/// box `b`: the columns that differ from the bare canvas, over the middle half of the box's
/// height; `inset` keeps the shape's stroke out.
fn line_ink(shot: &Shot, b: (f64, f64, f64, f64), inset: f64) -> (f64, f64, f64, f64) {
    let s = f64::from(shot.width) / WINDOW_W;
    let (x0, x1) = (
        ((b.0 + inset) * s) as usize,
        ((b.0 + b.2 - inset) * s) as usize,
    );
    let y0 = ((b.1 + b.3 / 4.0) * s) as usize;
    let y1 = ((b.1 + b.3 * 3.0 / 4.0) * s) as usize;
    let at = |x: usize, y: usize| {
        let i = y * shot.line + x * shot.samples;
        [shot.data[i], shot.data[i + 1], shot.data[i + 2]]
    };
    let canvas = at(x0, y0);
    let marked =
        |x: usize| (y0..y1).any(|y| at(x, y).iter().zip(canvas).any(|(&a, b)| a.abs_diff(b) > 8));
    let left = (x0..x1).find(|&x| marked(x)).expect("the line is painted");
    let right = (x0..x1)
        .rev()
        .find(|&x| marked(x))
        .expect("the line is painted");
    (
        left as f64 / s,
        y0 as f64 / s,
        (right + 1 - left) as f64 / s,
        (y1 - y0) as f64 / s,
    )
}

/// Mark-coloured pixels in the stretch of `line` between the fractions `from` and `to` of its
/// width.
fn wave(shot: &Shot, line: (f64, f64, f64, f64), from: f64, to: f64, mark: [u8; 3]) -> usize {
    let part = (line.0 + line.2 * from, line.1, line.2 * (to - from), line.3);
    near(shot, part, mark, MARK_TOL)
}

/// Opens `board` headless in `appearance` and returns the tree and a decoded screenshot.
async fn shot_of(board: &str, appearance: &str) -> (Value, Shot) {
    let pilot = Pilot::start().await;
    let dir = tempfile::TempDir::new().unwrap();
    let mut launch = launch_with("headless", &[&fixture(board)]);
    launch["appearance"] = json!(appearance);
    pilot.ok("launch", launch).await;
    let tree = pilot
        .ok("tree", json!({"wait_for": {"id": ["board"]}}))
        .await;
    let path = dir.path().join(format!("mark-{appearance}.png"));
    pilot.ok("screenshot", json!({"save_to": path})).await;
    (tree, decode(&path))
}

/// The wave sits under "pаypal", the first six of the label's sixteen characters, and
/// nowhere under ".com", under "login" or on the label whose words each keep to one script.
async fn the_wave_shows(appearance: &str, mark: [u8; 3]) {
    let (tree, shot) = shot_of("hidden/lookalike.board", appearance).await;
    let mixed = line_ink(&shot, rect(node(&tree, "shape-lkMix001")), 8.0);
    let word = wave(&shot, mixed, 0.0, 0.25, mark);
    // "pаypal" ends just past 0.38 of the ink in the hand face, so the strip under ".com"
    // starts clear of the wave's last crest.
    let dot_com = wave(&shot, mixed, 0.42, 0.62, mark);
    let login = wave(&shot, mixed, 0.7, 1.0, mark);
    let plain = line_ink(&shot, rect(node(&tree, "shape-lkPlain1")), 8.0);
    let quiet = wave(&shot, plain, 0.0, 1.0, mark);
    assert!(word >= 10, "a wave under the mixed word: {word} pixels");
    assert!(
        dot_com < 5,
        "no wave past the mixed word's end: {dot_com} pixels"
    );
    assert!(login < 5, "no wave under the plain word: {login} pixels");
    assert!(
        quiet < 5,
        "no wave on a script-per-word label: {quiet} pixels"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mixed_script_word_is_underlined_on_the_canvas() {
    the_wave_shows("dark", MARK).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mixed_script_word_is_underlined_in_the_light_appearance() {
    the_wave_shows("light", MARK_LIGHT).await;
}

/// Between two Arabic words the flagged word is in the middle whichever way the line runs,
/// so the wave is in the middle fifth and not under the outer fifths.
#[tokio::test(flavor = "multi_thread")]
async fn the_wave_follows_its_word_on_a_right_to_left_line() {
    let (tree, shot) = shot_of("hidden/lookalike-rtl.board", "dark").await;
    let line = line_ink(&shot, rect(node(&tree, "shape-lkRtl001")), 8.0);
    let (left, mid, right) = (
        wave(&shot, line, 0.0, 0.2, MARK),
        wave(&shot, line, 0.4, 0.6, MARK),
        wave(&shot, line, 0.8, 1.0, MARK),
    );
    assert!(mid >= 5, "a wave under the mixed word: {mid} pixels");
    assert!(
        left < 5 && right < 5,
        "no wave under the Arabic: {left} left, {right} right"
    );
}

/// The ink may sit off the shape's middle by the side bearings of the first and last glyph.
const CENTRE_TOL: f64 = 6.0;

/// Painted far narrower than an em per letter, or as missing-glyph boxes where no font has
/// Arabic, the line's middle is the box's either way.
#[tokio::test(flavor = "multi_thread")]
async fn a_right_to_left_label_sits_on_its_boxs_centre() {
    let (tree, shot) = shot_of("hidden/lookalike-rtl.board", "dark").await;
    let boxed = rect(node(&tree, "shape-lkRtl001"));
    let line = line_ink(&shot, boxed, 8.0);
    let (ink, middle) = (centre(line).0, centre(boxed).0);
    assert!(
        (ink - middle).abs() <= CENTRE_TOL,
        "the ink is centred on {ink}, the box on {middle}"
    );
}
