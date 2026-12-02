//! The style card's fixed choices: each row, the picks it offers, the style patch a pick makes
//! and the swatch a colour pick is painted with.

use gpui_kit::Rgba;
use placemat_core::board::{Appearance, Colour, Dash, FillStyle, Head};
use placemat_core::edit::{
    Document, FillSet, Mixed, StylePatch, StyleSummary, Tools, style_summary,
};

use crate::viewer::paint;

/// One row of the style card.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    /// Outline colour.
    Stroke,
    /// Fill colour.
    Fill,
    /// Fill pattern.
    FillStyle,
    /// Outline width.
    Width,
    /// Hand-drawn wobble.
    Roughness,
    /// Dash pattern.
    Dash,
    /// Mark at a line's start.
    StartHead,
    /// Mark at a line's end.
    EndHead,
}

/// Every row in card order.
pub const ROWS: [Row; 8] = [
    Row::Stroke,
    Row::Fill,
    Row::FillStyle,
    Row::Width,
    Row::Roughness,
    Row::Dash,
    Row::StartHead,
    Row::EndHead,
];

impl Row {
    /// The row's part of its toggles' ids.
    pub fn slug(self) -> &'static str {
        match self {
            Row::Stroke => "stroke",
            Row::Fill => "fill",
            Row::FillStyle => "fill-style",
            Row::Width => "width",
            Row::Roughness => "roughness",
            Row::Dash => "dash",
            Row::StartHead => "head-start",
            Row::EndHead => "head-end",
        }
    }

    /// The row's name in its toggles' tooltips.
    pub fn label(self) -> &'static str {
        match self {
            Row::Stroke => "Stroke colour",
            Row::Fill => "Fill colour",
            Row::FillStyle => "Fill style",
            Row::Width => "Stroke width",
            Row::Roughness => "Roughness",
            Row::Dash => "Dash",
            Row::StartHead => "Start head",
            Row::EndHead => "End head",
        }
    }

    /// The short heading beside the row.
    pub fn heading(self) -> &'static str {
        match self {
            Row::Stroke => "Stroke",
            Row::Fill => "Fill",
            Row::FillStyle => "Pattern",
            Row::Width => "Width",
            Row::Roughness => "Roughness",
            Row::Dash => "Dash",
            Row::StartHead => "Start",
            Row::EndHead => "End",
        }
    }

    /// The row's choices in card order.
    pub fn choices(self) -> &'static [Choice] {
        match self {
            Row::Stroke => &STROKES,
            Row::Fill => &FILLS,
            Row::FillStyle => &FILL_STYLES,
            Row::Width => &WIDTHS,
            Row::Roughness => &ROUGHNESSES,
            Row::Dash => &DASHES,
            Row::StartHead => &START_HEADS,
            Row::EndHead => &END_HEADS,
        }
    }

    /// Whether the summarised elements take this row at all.
    pub fn shown(self, s: &StyleSummary) -> bool {
        match self {
            Row::Stroke => s.stroke_colour != Mixed::Absent,
            Row::Fill => s.fill_colour != Mixed::Absent,
            Row::FillStyle => s.fill_style != Mixed::Absent,
            Row::Width => s.width != Mixed::Absent,
            Row::Roughness => s.roughness != Mixed::Absent,
            Row::Dash => s.dash != Mixed::Absent,
            Row::StartHead => s.start_head != Mixed::Absent,
            Row::EndHead => s.end_head != Mixed::Absent,
        }
    }
}

/// What one toggle sets.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    /// Outline colour.
    Stroke(Colour),
    /// Fill colour, or unfilled.
    Fill(Option<Colour>),
    /// Fill pattern.
    FillStyle(FillStyle),
    /// Outline width in tenths.
    Width(u16),
    /// Hand-drawn wobble in tenths.
    Roughness(u16),
    /// Dash pattern.
    Dash(Dash),
    /// Mark at a line's start.
    StartHead(Head),
    /// Mark at a line's end.
    EndHead(Head),
}

impl Pick {
    /// The row this pick sits in.
    pub fn row(self) -> Row {
        match self {
            Pick::Stroke(_) => Row::Stroke,
            Pick::Fill(_) => Row::Fill,
            Pick::FillStyle(_) => Row::FillStyle,
            Pick::Width(_) => Row::Width,
            Pick::Roughness(_) => Row::Roughness,
            Pick::Dash(_) => Row::Dash,
            Pick::StartHead(_) => Row::StartHead,
            Pick::EndHead(_) => Row::EndHead,
        }
    }

    /// The restyle that sets only this pick's field; a fill colour gives an unfilled shape
    /// `fill_style`.
    pub fn patch(self, fill_style: FillStyle) -> StylePatch {
        let mut p = StylePatch::default();
        match self {
            Pick::Stroke(c) => p.stroke_colour = Some(c),
            Pick::Fill(None) => p.fill = Some(FillSet::None),
            Pick::Fill(Some(colour)) => {
                p.fill = Some(FillSet::Colour {
                    colour,
                    style_if_unfilled: fill_style,
                });
            }
            Pick::FillStyle(s) => p.fill = Some(FillSet::Style(s)),
            Pick::Width(w) => p.width = Some(w),
            Pick::Roughness(r) => p.roughness = Some(r),
            Pick::Dash(d) => p.dash = Some(d),
            Pick::StartHead(h) => p.start_head = Some(h),
            Pick::EndHead(h) => p.end_head = Some(h),
        }
        p
    }

    /// Whether every summarised element holds exactly this pick's value.
    pub fn checked(self, s: &StyleSummary) -> bool {
        match self {
            Pick::Stroke(c) => s.stroke_colour == Mixed::Uniform(c),
            Pick::Fill(c) => s.fill_colour == Mixed::Uniform(c),
            Pick::FillStyle(f) => s.fill_style == Mixed::Uniform(f),
            Pick::Width(w) => s.width == Mixed::Uniform(w),
            Pick::Roughness(r) => s.roughness == Mixed::Uniform(r),
            Pick::Dash(d) => s.dash == Mixed::Uniform(d),
            Pick::StartHead(h) => s.start_head == Mixed::Uniform(h),
            Pick::EndHead(h) => s.end_head == Mixed::Uniform(h),
        }
    }
}

/// One toggle on the card: its slug and what it sets.
#[non_exhaustive]
#[derive(Clone, Copy, Debug)]
pub struct Choice {
    /// The choice's part of its toggle's id and tooltip.
    pub slug: &'static str,
    /// What the toggle sets.
    pub pick: Pick,
}

impl Choice {
    /// The toggle's element id, `style-<row>-<choice>`.
    pub fn id(&self) -> String {
        format!("style-{}-{}", self.pick.row().slug(), self.slug)
    }

    /// The toggle's tooltip and accessible name, `<row label> <choice>`.
    pub fn tooltip(&self) -> String {
        format!("{} {}", self.pick.row().label(), self.slug)
    }
}

/// The style the card shows: the selection's summary when anything is selected, else the
/// active tool's defaults. `None` when no row is shown, as for Select with nothing selected.
pub fn card_rows(doc: &Document, tools: &Tools) -> Option<StyleSummary> {
    let s = if doc.selection().is_empty() {
        tools.style_defaults()
    } else {
        style_summary(doc)
    };
    ROWS.iter().any(|r| r.shown(&s)).then_some(s)
}

/// The colour `colour` is painted with on the canvas, so a swatch matches the shapes.
pub fn swatch(colour: Colour, appearance: Appearance) -> Rgba {
    paint::rgba(colour.shown(appearance))
}

const fn choice(slug: &'static str, pick: Pick) -> Choice {
    Choice { slug, pick }
}

// Excalidraw's quick picks: its black, then open-color shades, index 4 for the stroke hues and
// index 1 for the fills.
const STROKES: [Choice; 5] = [
    choice("black", Pick::Stroke(Colour::rgb(0x1e, 0x1e, 0x1e))),
    choice("red", Pick::Stroke(Colour::rgb(0xe0, 0x31, 0x31))),
    choice("green", Pick::Stroke(Colour::rgb(0x2f, 0x9e, 0x44))),
    choice("blue", Pick::Stroke(Colour::rgb(0x19, 0x71, 0xc2))),
    choice("yellow", Pick::Stroke(Colour::rgb(0xf0, 0x8c, 0x00))),
];

const FILLS: [Choice; 5] = [
    choice("none", Pick::Fill(None)),
    choice("red", Pick::Fill(Some(Colour::rgb(0xff, 0xc9, 0xc9)))),
    choice("green", Pick::Fill(Some(Colour::rgb(0xb2, 0xf2, 0xbb)))),
    choice("blue", Pick::Fill(Some(Colour::rgb(0xa5, 0xd8, 0xff)))),
    choice("yellow", Pick::Fill(Some(Colour::rgb(0xff, 0xec, 0x99)))),
];

// Every pattern the format stores, so a zigzag read from a file still shows checked.
const FILL_STYLES: [Choice; 4] = [
    choice("hachure", Pick::FillStyle(FillStyle::Hachure)),
    choice("cross-hatch", Pick::FillStyle(FillStyle::CrossHatch)),
    choice("solid", Pick::FillStyle(FillStyle::Solid)),
    choice("zigzag", Pick::FillStyle(FillStyle::Zigzag)),
];

const WIDTHS: [Choice; 3] = [
    choice("1", Pick::Width(10)),
    choice("2", Pick::Width(20)),
    choice("4", Pick::Width(40)),
];

const ROUGHNESSES: [Choice; 3] = [
    choice("0", Pick::Roughness(0)),
    choice("1", Pick::Roughness(10)),
    choice("2", Pick::Roughness(20)),
];

const DASHES: [Choice; 3] = [
    choice("solid", Pick::Dash(Dash::Solid)),
    choice("dashed", Pick::Dash(Dash::Dashed)),
    choice("dotted", Pick::Dash(Dash::Dotted)),
];

const START_HEADS: [Choice; 5] = [
    choice("none", Pick::StartHead(Head::None)),
    choice("arrow", Pick::StartHead(Head::Arrow)),
    choice("triangle", Pick::StartHead(Head::Triangle)),
    choice("bar", Pick::StartHead(Head::Bar)),
    choice("dot", Pick::StartHead(Head::Dot)),
];

const END_HEADS: [Choice; 5] = [
    choice("none", Pick::EndHead(Head::None)),
    choice("arrow", Pick::EndHead(Head::Arrow)),
    choice("triangle", Pick::EndHead(Head::Triangle)),
    choice("bar", Pick::EndHead(Head::Bar)),
    choice("dot", Pick::EndHead(Head::Dot)),
];

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use placemat_core::board::{
        Appearance, Arrow, ArrowEnd, Board, Boxed, Colour, Dash, Element, ElementId, Fill,
        FillStyle, Head, Kind, Point, Rng, Seed, Size, ZKey, load, write,
    };
    use placemat_core::edit::{
        Document, FillSet, Mixed, StylePatch, StyleSummary, ToolKind, Tools,
    };
    use placemat_core::scene::{FixedAdvance, Scene};

    use super::{Choice, Pick, ROWS, Row, card_rows, swatch};
    use crate::viewer::paint;

    const MEASURE: FixedAdvance = FixedAdvance::new(0.6, 1.25);

    fn black() -> Colour {
        hex(0x1e1e1e)
    }

    fn id(s: &str) -> ElementId {
        ElementId::new(s).unwrap()
    }

    /// A 200 x 100 box at the origin, solid #a5d8ff, outlined in `stroke`.
    fn rect(i: &str, z: &str, stroke: Colour) -> Element {
        let mut b = Boxed::new(Point::new(0, 0), Size::new(200, 100));
        b.fill = Fill::Colour {
            colour: hex(0xa5d8ff),
            style: FillStyle::Solid,
        };
        let mut e = Element::new(
            id(i),
            Seed::new(1).unwrap(),
            ZKey::new(z).unwrap(),
            Kind::Rect(b),
        );
        e.stroke.colour = stroke;
        e
    }

    /// A free arrow from (0, 300) to (200, 300) with the default heads.
    fn arrow(i: &str, z: &str) -> Element {
        let a = Arrow::new(
            ArrowEnd::Free(Point::new(0, 300)),
            ArrowEnd::Free(Point::new(200, 300)),
        );
        Element::new(
            id(i),
            Seed::new(2).unwrap(),
            ZKey::new(z).unwrap(),
            Kind::Arrow(a),
        )
    }

    fn doc_with(elements: Vec<Element>, selected: &[&str]) -> Document {
        let mut board = Board::new();
        for e in elements {
            board.insert(e).unwrap();
        }
        let loaded = load(write(&board).unwrap().as_bytes()).unwrap();
        let scene = Scene::build(&loaded.board, &MEASURE);
        let mut doc = Document::new(loaded, scene);
        doc.select(selected.iter().map(|i| id(i)).collect());
        doc
    }

    fn hex(v: u32) -> Colour {
        let [_, r, g, b] = v.to_be_bytes();
        Colour::rgb(r, g, b)
    }

    fn all() -> Vec<&'static Choice> {
        ROWS.iter().flat_map(|r| r.choices().iter()).collect()
    }

    fn picks(row: Row) -> Vec<Pick> {
        row.choices().iter().map(|c| c.pick).collect()
    }

    fn only(set: impl FnOnce(&mut StylePatch)) -> StylePatch {
        let mut p = StylePatch::default();
        set(&mut p);
        p
    }

    #[test]
    fn every_choice_has_a_unique_style_row_choice_id() {
        let ids: Vec<String> = all().iter().map(|c| c.id()).collect();
        let unique: BTreeSet<&String> = ids.iter().collect();
        assert_eq!(unique.len(), ids.len(), "{ids:?}");
        assert_eq!(ids.len(), 33, "{ids:?}");
        for want in [
            "style-stroke-red",
            "style-fill-none",
            "style-fill-style-zigzag",
            "style-width-2",
            "style-roughness-0",
            "style-dash-dotted",
            "style-head-start-none",
            "style-head-end-arrow",
        ] {
            assert!(ids.iter().any(|i| i == want), "{want} missing from {ids:?}");
        }
        for row in ROWS {
            for c in row.choices() {
                assert_eq!(c.pick.row(), row, "{} sits in its own row", c.id());
                let prefix = format!("style-{}-", row.slug());
                assert!(c.id().starts_with(&prefix), "{}", c.id());
            }
        }
    }

    #[test]
    fn a_tooltip_names_the_row_and_the_choice() {
        let name = |id: &str| {
            all()
                .into_iter()
                .find(|c| c.id() == id)
                .map(|c| c.tooltip())
                .unwrap_or_else(|| panic!("no {id}"))
        };
        assert_eq!(name("style-stroke-red"), "Stroke colour red");
        assert_eq!(name("style-fill-none"), "Fill colour none");
        assert_eq!(
            name("style-fill-style-cross-hatch"),
            "Fill style cross-hatch"
        );
        assert_eq!(name("style-width-4"), "Stroke width 4");
        assert_eq!(name("style-roughness-1"), "Roughness 1");
        assert_eq!(name("style-dash-dashed"), "Dash dashed");
        assert_eq!(name("style-head-start-dot"), "Start head dot");
        assert_eq!(name("style-head-end-triangle"), "End head triangle");
    }

    #[test]
    fn the_choices_are_excalidraws_quick_picks_and_the_format_values() {
        let strokes = [0x1e1e1e, 0xe03131, 0x2f9e44, 0x1971c2, 0xf08c00];
        assert_eq!(picks(Row::Stroke), strokes.map(|v| Pick::Stroke(hex(v))));
        let fills = [0xffc9c9, 0xb2f2bb, 0xa5d8ff, 0xffec99].map(|v| Pick::Fill(Some(hex(v))));
        let mut want = vec![Pick::Fill(None)];
        want.extend(fills);
        assert_eq!(picks(Row::Fill), want);
        let styles = [
            FillStyle::Hachure,
            FillStyle::CrossHatch,
            FillStyle::Solid,
            FillStyle::Zigzag,
        ];
        assert_eq!(picks(Row::FillStyle), styles.map(Pick::FillStyle));
        assert_eq!(picks(Row::Width), [10, 20, 40].map(Pick::Width));
        assert_eq!(picks(Row::Roughness), [0, 10, 20].map(Pick::Roughness));
        let dashes = [Dash::Solid, Dash::Dashed, Dash::Dotted];
        assert_eq!(picks(Row::Dash), dashes.map(Pick::Dash));
        let heads = [
            Head::None,
            Head::Arrow,
            Head::Triangle,
            Head::Bar,
            Head::Dot,
        ];
        assert_eq!(picks(Row::StartHead), heads.map(Pick::StartHead));
        assert_eq!(picks(Row::EndHead), heads.map(Pick::EndHead));
    }

    #[test]
    fn a_pick_patches_only_its_own_field() {
        let red = hex(0xe03131);
        let z = FillStyle::Zigzag;
        assert_eq!(
            Pick::Stroke(red).patch(z),
            only(|p| p.stroke_colour = Some(red))
        );
        assert_eq!(Pick::Width(40).patch(z), only(|p| p.width = Some(40)));
        assert_eq!(Pick::Roughness(0).patch(z), only(|p| p.roughness = Some(0)));
        assert_eq!(
            Pick::Dash(Dash::Dotted).patch(z),
            only(|p| p.dash = Some(Dash::Dotted))
        );
        assert_eq!(
            Pick::StartHead(Head::Bar).patch(z),
            only(|p| p.start_head = Some(Head::Bar))
        );
        assert_eq!(
            Pick::EndHead(Head::Dot).patch(z),
            only(|p| p.end_head = Some(Head::Dot))
        );
        assert_eq!(
            Pick::Fill(None).patch(z),
            only(|p| p.fill = Some(FillSet::None))
        );
        let solid = Pick::FillStyle(FillStyle::Solid).patch(z);
        assert_eq!(
            solid,
            only(|p| p.fill = Some(FillSet::Style(FillStyle::Solid)))
        );
        let filled = FillSet::Colour {
            colour: red,
            style_if_unfilled: z,
        };
        assert_eq!(
            Pick::Fill(Some(red)).patch(z),
            only(|p| p.fill = Some(filled))
        );
    }

    #[test]
    fn a_swatch_paints_as_the_canvas_shows_its_colour() {
        let red = hex(0xe03131);
        for a in [Appearance::Light, Appearance::Dark] {
            assert_eq!(swatch(red, a), paint::rgba(red.shown(a)), "{a:?}");
        }
        assert_ne!(
            swatch(red, Appearance::Light),
            swatch(red, Appearance::Dark)
        );
    }

    #[test]
    fn a_uniform_row_checks_its_value_and_mixed_absent_or_unknown_check_nothing() {
        let mut s = StyleSummary::default();
        s.stroke_colour = Mixed::Uniform(hex(0xe03131));
        s.fill_colour = Mixed::Uniform(None);
        s.width = Mixed::Mixed;
        s.roughness = Mixed::Uniform(30);
        let checked = |row: Row| -> Vec<String> {
            row.choices()
                .iter()
                .filter(|c| c.pick.checked(&s))
                .map(|c| c.id())
                .collect()
        };
        assert_eq!(checked(Row::Stroke), ["style-stroke-red"]);
        assert_eq!(checked(Row::Fill), ["style-fill-none"]);
        assert!(checked(Row::Width).is_empty(), "mixed checks nothing");
        assert!(
            checked(Row::Roughness).is_empty(),
            "a value off the palette checks nothing"
        );
        assert!(checked(Row::Dash).is_empty(), "absent checks nothing");
        for row in [Row::Stroke, Row::Fill, Row::Width, Row::Roughness] {
            assert!(row.shown(&s), "{row:?}");
        }
        for row in [Row::FillStyle, Row::Dash, Row::StartHead, Row::EndHead] {
            assert!(!row.shown(&s), "{row:?}");
        }
    }

    #[test]
    fn select_with_nothing_selected_hides_the_card() {
        let doc = doc_with(vec![rect("a", "a1", black())], &[]);
        assert_eq!(card_rows(&doc, &Tools::new(Rng::seeded(7))), None);
    }

    #[test]
    fn a_creation_tool_shows_its_defaults() {
        let doc = doc_with(Vec::new(), &[]);
        let mut tools = Tools::new(Rng::seeded(7));
        tools.set(ToolKind::Rect, &doc);
        let s = card_rows(&doc, &tools).expect("the rect tool shows the card");
        for row in [
            Row::Stroke,
            Row::Fill,
            Row::FillStyle,
            Row::Width,
            Row::Roughness,
            Row::Dash,
        ] {
            assert!(row.shown(&s), "{row:?}");
        }
        assert!(
            !Row::StartHead.shown(&s) && !Row::EndHead.shown(&s),
            "{s:?}"
        );
        assert!(Pick::Stroke(black()).checked(&s));
        assert!(Pick::Fill(None).checked(&s));
        assert!(Pick::FillStyle(FillStyle::Hachure).checked(&s));
        assert!(Pick::Width(20).checked(&s));
        assert!(Pick::Roughness(10).checked(&s));
        assert!(Pick::Dash(Dash::Solid).checked(&s));

        tools.set(ToolKind::Arrow, &doc);
        let s = card_rows(&doc, &tools).expect("the arrow tool shows the card");
        assert!(Row::StartHead.shown(&s) && Row::EndHead.shown(&s), "{s:?}");
        assert!(!Row::Fill.shown(&s) && !Row::FillStyle.shown(&s), "{s:?}");
        assert!(Pick::StartHead(Head::None).checked(&s));
        assert!(Pick::EndHead(Head::Arrow).checked(&s));
    }

    #[test]
    fn a_selection_shows_its_own_rows() {
        let red = hex(0xe03131);
        let tools = Tools::new(Rng::seeded(7));
        let elements = || {
            vec![
                rect("a", "a1", black()),
                rect("c", "a2", red),
                arrow("x", "a3"),
            ]
        };

        let s = card_rows(&doc_with(elements(), &["a", "x"]), &tools).expect("a selection shows");
        assert!(
            ROWS.iter().all(|r| r.shown(&s)),
            "a box and an arrow take every row: {s:?}"
        );
        assert!(Pick::Fill(Some(hex(0xa5d8ff))).checked(&s));
        assert!(Pick::FillStyle(FillStyle::Solid).checked(&s));
        assert!(Pick::Stroke(black()).checked(&s));

        let s = card_rows(&doc_with(elements(), &["a", "c"]), &tools).expect("a selection shows");
        assert!(
            Row::Stroke.choices().iter().all(|c| !c.pick.checked(&s)),
            "mixed strokes check nothing: {s:?}"
        );
        assert!(Pick::Width(20).checked(&s), "the widths agree");
        assert!(!Row::EndHead.shown(&s), "boxes take no heads");
    }
}
