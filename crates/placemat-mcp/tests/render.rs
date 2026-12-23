//! `render_board` through an in-process client: the image and what the text after it says.

use placemat_core::board::LIMITS;
use resvg::tiny_skia::Pixmap;
use serde_json::{Value, json};

use crate::common::{BOX, Harness, IMAGE_NOTICE, NOTICE};

/// BOX's rectangle grown to 10000 by 5000 units, so the default `max_side` scales it down.
pub fn big() -> String {
    BOX.replace("size 200 100", "size 10000 5000")
}

fn decoded(png: &[u8]) -> Pixmap {
    Pixmap::decode_png(png).unwrap()
}

#[tokio::test]
async fn a_board_renders_as_a_png_with_what_it_shows() {
    let h = Harness::start(&[("a.board", BOX)]).await;
    let picture = h.render(json!({"path": "a.board"})).await;
    let body = &picture.body;
    let mut keys: Vec<&str> = body
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "drawn", "height", "path", "region", "revision", "scale", "width"
        ]
    );
    let image = decoded(&picture.png);
    assert_eq!(
        (json!(image.width()), json!(image.height())),
        (body["width"].clone(), body["height"].clone())
    );
    assert_eq!(body["path"], "a.board");
    assert_eq!(body["scale"], 2.0);
    assert_eq!(body["drawn"], 1);
    let read = h.ok("read_board", json!({"path": "a.board"})).await;
    assert_eq!(body["revision"], read["revision"]);
    // The whole board is its bounds plus the margin, in whole units.
    let (bounds, shown) = (&read["bounds"], &body["region"]);
    assert!(
        shown["x"].as_i64() < bounds["x"].as_i64() && shown["w"].as_i64() > bounds["w"].as_i64(),
        "{shown} around {bounds}"
    );
}

#[tokio::test]
async fn the_long_side_follows_max_side_clamped_to_256_through_1568() {
    let h = Harness::start(&[("big.board", &big())]).await;
    for (max_side, side) in [
        (None, 1568),
        (Some(4000), 1568),
        (Some(1000), 1000),
        (Some(256), 256),
        (Some(10), 256),
        (Some(0), 256),
    ] {
        let mut args = json!({"path": "big.board"});
        if let Some(m) = max_side {
            args["max_side"] = json!(m);
        }
        let picture = h.render(args).await;
        let image = decoded(&picture.png);
        assert_eq!(image.width().max(image.height()), side, "{max_side:?}");
        assert!(
            picture.body["scale"].as_f64().unwrap() < 1.0,
            "{max_side:?}"
        );
    }
}

#[tokio::test]
async fn a_region_is_drawn_at_up_to_two_pixels_a_unit_and_echoed() {
    let h = Harness::start(&[("a.board", BOX)]).await;
    let region = json!({"x": 0, "y": 0, "w": 100, "h": 50});
    let picture = h.render(json!({"path": "a.board", "region": region})).await;
    let b = &picture.body;
    assert_eq!(
        (
            &b["region"],
            &b["scale"],
            &b["width"],
            &b["height"],
            &b["drawn"]
        ),
        (&region, &json!(2.0), &json!(200), &json!(100), &json!(1))
    );
    let away = h
        .render(json!({"path": "a.board", "region": {"x": 5000, "y": 5000, "w": 40, "h": 30}}))
        .await;
    assert_eq!(away.body["drawn"], 0);
    let image = decoded(&away.png);
    assert_eq!((image.width(), image.height()), (80, 60));
    assert!(
        image
            .pixels()
            .iter()
            .all(|p| (p.red(), p.green(), p.blue(), p.alpha()) == (255, 255, 255, 255)),
        "a region that meets nothing is not blank"
    );
}

#[tokio::test]
async fn the_answer_the_tool_and_the_server_say_the_image_is_untrusted() {
    let h = Harness::start(&[("a.board", BOX)]).await;
    let picture = h.render(json!({"path": "a.board"})).await;
    assert!(
        picture
            .text
            .starts_with(&format!("{IMAGE_NOTICE}\n{NOTICE}\n")),
        "{}",
        picture.text
    );
    let info = h.info();
    let instructions = info.instructions.as_deref().unwrap();
    assert!(
        instructions.starts_with(NOTICE) && instructions.contains("render_board"),
        "{instructions}"
    );
    let tools = h.tools().await;
    let render = tools.iter().find(|t| t.name == "render_board").unwrap();
    let description = render.description.as_deref().unwrap();
    for word in [
        "max_side",
        "region",
        "untrusted",
        "png_bytes",
        "busy",
        "timed_out",
    ] {
        assert!(description.contains(word), "{word}");
    }
}

/// 128 texts of 16 lines of 256 letters: two usvg nodes a glyph puts it past the PNG node cap.
fn wordy() -> String {
    use placemat_core::board::{Board, Element, ElementId, Kind, Point, Seed, Text, write};
    let content = vec!["x".repeat(256); 16].join("\n");
    let mut b = Board::new();
    for i in 0..128u32 {
        let text = Text::new(Point::new(0, 0), content.clone());
        let e = Element::new(
            ElementId::new(&format!("t{i}")).unwrap(),
            Seed::new(i + 1).unwrap(),
            b.next_z().unwrap(),
            Kind::Text(text),
        );
        b.insert(e).unwrap();
    }
    write(&b).unwrap()
}

#[tokio::test]
async fn an_empty_board_is_empty_whole_and_blank_in_a_region() {
    let h = Harness::start(&[("empty.board", "placemat-board version=1\n")]).await;
    assert_eq!(
        h.error("render_board", json!({"path": "empty.board"}))
            .await,
        json!({"code": "empty"})
    );
    let picture = h
        .render(json!({"path": "empty.board", "region": {"x": 0, "y": 0, "w": 10, "h": 10}}))
        .await;
    assert_eq!(
        (&picture.body["drawn"], &picture.body["width"]),
        (&json!(0), &json!(20))
    );
}

#[tokio::test]
async fn too_much_detail_is_too_large_for_detail() {
    // The detail cap is met only after the elements before it are drawn, which a test build
    // takes longer than the production deadline to do.
    let h = Harness::start_with(&[("wordy.board", &wordy())], |o| {
        o.render_deadline(std::time::Duration::from_secs(120))
    })
    .await;
    assert_eq!(
        h.error("render_board", json!({"path": "wordy.board"}))
            .await,
        json!({"code": "too_large", "cap": "detail"})
    );
}

#[tokio::test]
async fn a_png_past_the_byte_cap_is_too_large_for_png_bytes_and_one_at_it_passes() {
    let h = Harness::start(&[("a.board", BOX)]).await;
    let png = h.render(json!({"path": "a.board"})).await.png;
    // A PNG over the cap gets a second, filtered encoding, so a refusal needs both over it.
    let size = png.len();
    let smallest = size.min(decoded(&png).encode_png().unwrap().len());
    for (cap, passes) in [(size, true), (smallest - 1, false)] {
        let h = Harness::start_with(&[("a.board", BOX)], |o| o.render_png_bytes_max(cap)).await;
        let answer = h.render_or_error(json!({"path": "a.board"})).await;
        match (answer, passes) {
            (Ok(_), true) => {}
            (Err(error), false) => {
                assert_eq!(error, json!({"code": "too_large", "cap": "png_bytes"}))
            }
            (Ok(_), false) => panic!("a PNG over the cap in both encodings passed"),
            (Err(error), true) => panic!("a PNG at the cap failed: {error}"),
        }
    }
}

#[tokio::test]
async fn a_region_without_area_is_refused_by_render_board_only() {
    let h = Harness::start(&[("a.board", BOX)]).await;
    for region in [
        json!({"x": 0, "y": 0, "w": 0, "h": 5}),
        json!({"x": 0, "y": 0, "w": 5, "h": 0}),
    ] {
        let error = h
            .error("render_board", json!({"path": "a.board", "region": region}))
            .await;
        assert_eq!(error["code"], "invalid_arguments", "{region}");
        let read = h
            .ok("read_board", json!({"path": "a.board", "region": region}))
            .await;
        assert_eq!(read["path"], "a.board", "{region}");
    }
}

#[tokio::test]
async fn a_region_without_area_is_refused_before_the_board_is_read() {
    let h = Harness::start(&[("a.board", BOX)]).await;
    let region = json!({"x": 0, "y": 0, "w": 0, "h": 5});
    let error = h
        .error(
            "render_board",
            json!({"path": "nope.board", "region": region}),
        )
        .await;
    assert_eq!(error["code"], "invalid_arguments", "{error}");
}

#[tokio::test]
async fn a_region_at_the_edge_of_the_range_renders_blank() {
    let h = Harness::start(&[("a.board", BOX)]).await;
    let region = json!({"x": i32::MAX, "y": i32::MIN, "w": u32::MAX, "h": 1});
    let picture = h.render(json!({"path": "a.board", "region": region})).await;
    let b = &picture.body;
    assert_eq!(
        (&b["drawn"], &b["width"], &b["height"]),
        (&json!(0), &json!(1568), &json!(1))
    );
    let image = decoded(&picture.png);
    assert!(
        image
            .pixels()
            .iter()
            .all(|p| (p.red(), p.green(), p.blue(), p.alpha()) == (255, 255, 255, 255)),
        "the edge region is not the white background"
    );
}

#[tokio::test]
async fn render_board_answers_read_board_s_codes_for_every_path() {
    let h = Harness::start(&[
        ("a.board", BOX),
        ("sub/deep.board", BOX),
        ("notes.txt", "x"),
        (".hidden.board", BOX),
        ("bad.board", "placemat-board version=1\nrect {"),
    ])
    .await;
    std::fs::write(
        h.root().join("big.board"),
        vec![b'\n'; LIMITS.hard_bytes + 1],
    )
    .unwrap();
    for path in [
        "",
        "/a.board",
        "../a.board",
        "sub//deep.board",
        ".hidden.board",
        "notes.txt",
        "CON.board",
        "nope.board",
        "sub/nope.board",
        "big.board",
        "bad.board",
    ] {
        let read: Value = h.error("read_board", json!({"path": path})).await;
        let render = h.error("render_board", json!({"path": path})).await;
        assert_eq!(render, read, "{path:?}");
    }
    assert_eq!(
        h.error("render_board", json!({"path": "big.board"})).await,
        json!({"code": "too_large", "cap": "file"})
    );
    #[cfg(unix)]
    {
        std::fs::remove_dir_all(h.root()).unwrap();
        assert_eq!(
            h.code("render_board", json!({"path": "a.board"})).await,
            "root_unavailable"
        );
    }
}
