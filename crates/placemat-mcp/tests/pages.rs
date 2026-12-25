//! `read_board` on boards too large for one answer, on a region, and on files that do not load.

use serde_json::{Value, json};

use crate::common::{BOX, Harness};

const PAGE_BYTES: usize = 65_536;

/// `n` boxes `g0`, `g1`, ... in paint order, 1,000 units apart, each with `label` when not empty.
fn grid(n: usize, label: &str) -> String {
    let mut text = String::from("placemat-board version=1\n");
    for i in 0..n {
        let label = if label.is_empty() {
            String::new()
        } else {
            format!("    label \"{label}\"\n")
        };
        text.push_str(&format!(
            "\nrect \"g{i}\" {{\n    at {} 0\n    seed 1\n    size 100 100\n    fill none\n    stroke \"#1e1e1e\" width=2 roughness=1 dash=solid\n{label}    z \"a{i:05}1\"\n}}\n",
            i * 1000
        ));
    }
    text
}

async fn page(h: &Harness, mut args: Value) -> (Vec<Value>, Value) {
    args["path"] = json!("g.board");
    let body = h.ok("read_board", args).await;
    (body["elements"].as_array().unwrap().clone(), body)
}

fn ids(elements: &[Value]) -> Vec<&str> {
    elements.iter().map(|e| e["id"].as_str().unwrap()).collect()
}

/// The bytes of a page's array as it is sent, when nothing in it needs escaping.
fn sent(elements: &[Value]) -> usize {
    serde_json::to_string(elements).unwrap().len()
}

#[tokio::test]
async fn pages_follow_limit_and_offset_in_paint_order() {
    let h = Harness::start(&[("g.board", &grid(501, ""))]).await;
    let (first, body) = page(&h, json!({})).await;
    assert_eq!(first.len(), 200, "the default limit");
    assert_eq!(
        (&body["next_offset"], &body["count"]),
        (&json!(200), &json!(501))
    );
    assert_eq!(ids(&first)[..3], ["g0", "g1", "g2"]);
    let (most, most_body) = page(&h, json!({"limit": 9999})).await;
    assert_eq!(most.len(), 500, "the limit is clamped to 500");
    assert_eq!(most_body["next_offset"], 500);
    assert_eq!(most_body["revision"], body["revision"]);
    let (last, last_body) = page(&h, json!({"offset": 500, "limit": 500})).await;
    assert_eq!(ids(&last), ["g500"]);
    assert!(last_body.get("next_offset").is_none(), "{last_body}");
    let (one, one_body) = page(&h, json!({"limit": 0, "offset": 7})).await;
    assert_eq!(ids(&one), ["g7"], "the limit is clamped to 1");
    assert_eq!(one_body["next_offset"], 8);
    let (none, none_body) = page(&h, json!({"offset": 501})).await;
    assert!(
        none.is_empty() && none_body.get("next_offset").is_none(),
        "{none_body}"
    );
    assert_eq!(none_body["count"], 501);
}

#[tokio::test]
async fn a_page_ends_before_the_element_that_would_pass_64_kib() {
    let h = Harness::start(&[("g.board", &grid(400, &"x".repeat(250)))]).await;
    let (first, body) = page(&h, json!({"limit": 500})).await;
    assert!(
        first.len() < 400,
        "the byte cap did not end the page: {}",
        first.len()
    );
    assert_eq!(body["next_offset"], first.len());
    assert!(sent(&first) <= PAGE_BYTES, "{}", sent(&first));
    let (second, _) = page(&h, json!({"limit": 500, "offset": first.len()})).await;
    let mut one_more = first.clone();
    one_more.push(second[0].clone());
    assert!(
        sent(&one_more) > PAGE_BYTES,
        "the page could have held one more"
    );
    let (all, expected): (Vec<&str>, Vec<String>) = (
        ids(&first).into_iter().chain(ids(&second)).collect(),
        (0..400).map(|i| format!("g{i}")).collect(),
    );
    assert_eq!(all, expected, "two pages, every element once");
}

#[tokio::test]
async fn the_byte_cap_counts_the_escaped_text() {
    // 4,096 overrides are 12 KiB as UTF-8 and 24 KiB as `\u202e`: three fit raw, two escaped.
    let content = vec!["\\u{202e}".repeat(256); 16].join("\\n");
    let mut board = String::from("placemat-board version=1\n");
    for i in 0..3 {
        board.push_str(&format!(
            "\ntext \"h{i}\" {{\n    at 0 {}\n    seed 1\n    content \"{content}\"\n    font family=hand size=20 align=left\n    stroke \"#1e1e1e\" width=2 roughness=1 dash=solid\n    z \"a{}\"\n}}\n",
            i * 1000,
            i + 1
        ));
    }
    let h = Harness::start(&[("g.board", &board)]).await;
    let (first, body) = page(&h, json!({})).await;
    assert_eq!(ids(&first), ["h0", "h1"]);
    assert_eq!(body["next_offset"], 2);
    assert!(
        first[0].get("cut").is_none(),
        "exactly at the caps: {}",
        first[0]["id"]
    );
    let (second, second_body) = page(&h, json!({"offset": 2})).await;
    assert_eq!(ids(&second), ["h2"]);
    assert!(second_body.get("next_offset").is_none());
}

#[tokio::test]
async fn a_region_keeps_the_elements_it_touches() {
    let h = Harness::start(&[("g.board", &grid(3, ""))]).await;
    let (_, whole) = page(&h, json!({})).await;
    let (inside, body) = page(
        &h,
        json!({"region": {"x": 900, "y": -50, "w": 300, "h": 300}}),
    )
    .await;
    assert_eq!(ids(&inside), ["g1"]);
    assert_eq!(body["count"], 1);
    assert_eq!(
        body["bounds"], whole["bounds"],
        "bounds are the whole board's"
    );
    let (nothing, body) = page(
        &h,
        json!({"region": {"x": -5000, "y": -5000, "w": 10, "h": 10}}),
    )
    .await;
    assert!(nothing.is_empty() && body["count"] == 0, "{body}");
    assert!(body["bounds"].is_object(), "{body}");
    let all = json!({"x": -100, "y": -100, "w": 5000, "h": 5000});
    let (paged, body) = page(&h, json!({"region": all, "limit": 1, "offset": 1})).await;
    assert_eq!(ids(&paged), ["g1"]);
    assert_eq!(
        (&body["count"], &body["next_offset"]),
        (&json!(3), &json!(2))
    );
}

#[tokio::test]
async fn a_region_at_the_edge_of_the_range_is_answered() {
    let h = Harness::start(&[("g.board", &grid(3, ""))]).await;
    let far = json!({"x": i32::MAX, "y": i32::MAX, "w": u32::MAX, "h": u32::MAX});
    assert_eq!(page(&h, json!({"region": far})).await.1["count"], 0);
    let everything = json!({"x": i32::MIN, "y": i32::MIN, "w": u32::MAX, "h": u32::MAX});
    assert_eq!(page(&h, json!({"region": everything})).await.1["count"], 3);
}

#[tokio::test]
async fn a_file_that_does_not_load_answers_a_fixed_code() {
    let h = Harness::start(&[
        ("text.board", "hello\n"),
        (
            "cut.board",
            "placemat-board version=1\n\nrect \"SECRETa\" {\n    at 0 0\n",
        ),
        (
            "nan.board",
            &BOX.replace("seed 1", "seed #nan")
                .replace("\"a\"", "\"SECRETb\""),
        ),
        ("newer.board", "placemat-board version=9\n{{{\n"),
        ("many.board", &grid(10_001, "")),
    ])
    .await;
    std::fs::write(
        h.root().join("utf8.board"),
        b"placemat-board version=1\n\xff\n",
    )
    .unwrap();
    let error = |name: &'static str| h.error("read_board", json!({"path": name}));
    assert_eq!(
        error("utf8.board").await,
        json!({"code": "load_failed", "class": "not_utf8"})
    );
    assert_eq!(
        error("text.board").await,
        json!({"code": "load_failed", "class": "not_a_board"})
    );
    assert_eq!(
        error("newer.board").await,
        json!({"code": "load_failed", "class": "newer"})
    );
    assert_eq!(
        error("many.board").await,
        json!({"code": "limit", "limit": "elements"})
    );
    for (name, class) in [("cut.board", "syntax"), ("nan.board", "invalid")] {
        let got = error(name).await;
        assert_eq!(
            (&got["code"], &got["class"]),
            (&json!("load_failed"), &json!(class)),
            "{name}"
        );
        assert!(
            got["line"].as_u64() >= Some(1) && got["col"].as_u64() >= Some(1),
            "{name}: {got}"
        );
        assert_eq!(got.as_object().unwrap().len(), 4, "{name}: {got}");
        let answer = h.call("read_board", json!({"path": name})).await;
        assert!(
            !answer.text.contains("SECRET"),
            "the loader's text left: {}",
            answer.text
        );
    }
}
