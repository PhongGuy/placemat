//! `render_board` through an in-process client: the image and what the text after it says.

use resvg::tiny_skia::Pixmap;
use serde_json::json;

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
