//! One element as the JSON `read_board` sends: its kind's geometry, its texts cut to the display
//! caps, and only the styles that differ from the defaults. The words are the format's own.

use placemat_core::board::{
    Align, ArrowEnd, Boxed, Dash, Element, Fill, FillStyle, Font, FontFamily, Head, Heads, Kind,
    Stroke, TEXT_LINE_CHARS_MAX, TEXT_LINES_MAX,
};
use placemat_core::scene::{Rect, Scene};
use placemat_core::text::lookalike_scripts;
use serde_json::{Map, Value, json};

/// `e` as JSON: `id`, `kind`, the kind's fields, and the styles that are not the default.
pub(crate) fn element(e: &Element, scene: &Scene) -> Value {
    let mut out = Map::new();
    out.insert("id".into(), json!(e.id.as_str()));
    // Text, lines and freehand have no stored box, so they answer the scene's.
    let placed = |out: &mut Map<String, Value>| {
        if let Some(Value::Object(r)) = scene.bounds_of(&e.id).map(outward) {
            out.extend(r);
        }
    };
    let kind = match &e.kind {
        Kind::Rect(b) => boxed(&mut out, "rect", b),
        Kind::Ellipse(b) => boxed(&mut out, "ellipse", b),
        Kind::Diamond(b) => boxed(&mut out, "diamond", b),
        Kind::Text(t) => {
            placed(&mut out);
            put_text(&mut out, "content", &t.content);
            let font = font(&t.font);
            if !font.is_empty() {
                out.insert("font".into(), Value::Object(font));
            }
            "text"
        }
        Kind::Arrow(a) => {
            out.insert("from".into(), end(&a.from));
            out.insert("to".into(), end(&a.to));
            if a.heads != Heads::default() {
                out.insert(
                    "heads".into(),
                    json!([head(a.heads.start), head(a.heads.end)]),
                );
            }
            if let Some(label) = &a.label {
                put_text(&mut out, "label", label);
            }
            "arrow"
        }
        Kind::Line(p) => {
            placed(&mut out);
            out.insert("points".into(), json!(p.points.len()));
            "line"
        }
        Kind::Freedraw(p) => {
            placed(&mut out);
            out.insert("points".into(), json!(p.points.len()));
            "freedraw"
        }
        // A kind a later core adds still answers where it sits.
        _ => {
            placed(&mut out);
            "unknown"
        }
    };
    out.insert("kind".into(), json!(kind));
    let stroke = stroke(&e.stroke);
    if !stroke.is_empty() {
        out.insert("stroke".into(), Value::Object(stroke));
    }
    Value::Object(out)
}

/// A scene rectangle in whole units, rounded outward so it covers everything drawn.
pub(crate) fn outward(r: Rect) -> Value {
    let (x, y) = (r.x0.floor(), r.y0.floor());
    json!({"x": x as i64, "y": y as i64, "w": (r.x1.ceil() - x) as i64, "h": (r.y1.ceil() - y) as i64})
}

/// A box's stored geometry, fill and label; returns the kind's name.
fn boxed(out: &mut Map<String, Value>, kind: &'static str, b: &Boxed) -> &'static str {
    out.insert("x".into(), json!(b.at.x));
    out.insert("y".into(), json!(b.at.y));
    out.insert("w".into(), json!(b.size.w));
    out.insert("h".into(), json!(b.size.h));
    if let Fill::Colour { colour, style } = b.fill {
        out.insert(
            "fill".into(),
            json!({"colour": colour.to_string(), "style": fill_style(style)}),
        );
    }
    if let Some(label) = &b.label {
        put_text(out, "label", label);
    }
    kind
}

/// Puts `text` under `key`, cut to the display caps, with `cut` and `lookalike` when they apply.
fn put_text(out: &mut Map<String, Value>, key: &str, text: &str) {
    let mut cut = false;
    let mut lines = Vec::new();
    for (i, line) in text.split('\n').enumerate() {
        if i == TEXT_LINES_MAX {
            cut = true;
            break;
        }
        let kept: String = line.chars().take(TEXT_LINE_CHARS_MAX).collect();
        cut |= kept.len() < line.len();
        lines.push(kept);
    }
    let sent = lines.join("\n");
    let scripts = lookalike_scripts(&sent);
    out.insert(key.into(), json!(sent));
    if cut {
        out.insert("cut".into(), json!(true));
    }
    if !scripts.is_empty() {
        out.insert("lookalike".into(), json!(scripts));
    }
}

/// An arrow end: the target and anchor when bound, the board point when free.
fn end(end: &ArrowEnd) -> Value {
    match end {
        ArrowEnd::Bound { target, anchor } => json!({
            "id": target.as_str(),
            "anchor": [f64::from(anchor.x) / 10_000.0, f64::from(anchor.y) / 10_000.0],
        }),
        ArrowEnd::Free(p) => json!({"x": p.x, "y": p.y}),
        _ => Value::Null,
    }
}

/// The stroke fields that differ from `Stroke::default`.
fn stroke(s: &Stroke) -> Map<String, Value> {
    let base = Stroke::default();
    let mut out = Map::new();
    if s.colour != base.colour {
        out.insert("colour".into(), json!(s.colour.to_string()));
    }
    if s.width != base.width {
        out.insert("width".into(), json!(tenths(s.width)));
    }
    if s.roughness != base.roughness {
        out.insert("roughness".into(), json!(tenths(s.roughness)));
    }
    if s.dash != base.dash {
        out.insert("dash".into(), json!(dash(s.dash)));
    }
    out
}

/// The font fields that differ from `Font::default`.
fn font(f: &Font) -> Map<String, Value> {
    let base = Font::default();
    let mut out = Map::new();
    if f.family != base.family {
        out.insert("family".into(), json!(family(f.family)));
    }
    if f.size != base.size {
        out.insert("size".into(), json!(tenths(f.size)));
    }
    if f.align != base.align {
        out.insert("align".into(), json!(align(f.align)));
    }
    out
}

/// A model number in tenths as board units.
fn tenths(n: u16) -> f64 {
    f64::from(n) / 10.0
}

fn dash(d: Dash) -> &'static str {
    match d {
        Dash::Solid => "solid",
        Dash::Dashed => "dashed",
        Dash::Dotted | _ => "dotted",
    }
}

fn fill_style(s: FillStyle) -> &'static str {
    match s {
        FillStyle::Hachure => "hachure",
        FillStyle::CrossHatch => "cross-hatch",
        FillStyle::Solid => "solid",
        FillStyle::Zigzag | _ => "zigzag",
    }
}

fn head(h: Head) -> &'static str {
    match h {
        Head::None => "none",
        Head::Arrow => "arrow",
        Head::Triangle => "triangle",
        Head::Bar => "bar",
        Head::Dot | _ => "dot",
    }
}

fn family(f: FontFamily) -> &'static str {
    match f {
        FontFamily::Hand => "hand",
        FontFamily::Normal => "normal",
        FontFamily::Code | _ => "code",
    }
}

fn align(a: Align) -> &'static str {
    match a {
        Align::Left => "left",
        Align::Center => "center",
        Align::Right | _ => "right",
    }
}
