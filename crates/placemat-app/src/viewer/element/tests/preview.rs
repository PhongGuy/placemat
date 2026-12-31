//! A frame in the middle of a gesture grants every element what the frame after release does.

use std::collections::BTreeMap;

use placemat_core::board::{
    Anchor, Arrow, ArrowEnd, Dash, ElementId as Id, Kind, Loaded, Path as Line, Point as At, Rng,
    Size as Side,
};
use placemat_core::edit::{
    Button, Document, Edit, Effect, Geometry as Reshaped, Pointer, ToolKind, Tools,
};

use super::hatch_cut::{CANVAS, centred};
use super::replay::with;
use super::share::{is_shared, together};
use super::slot::{
    CROSS, HACHURE, Random, SEED, boxed, cross_box, late_on_the_closer_price, random_board, six,
    under_a_failed_late_look,
};
use super::slot_price::{lost_views, on_the_closer_price, too_much_line};
use super::*;
use crate::viewer::budget::Left;
use crate::viewer::editor::{drafted, following, move_overrides};

/// What the app keeps between frames.
#[derive(Default)]
struct Kept {
    prices: PriceCache,
    fills: FillStore,
    cuts: CutStore,
}

/// A gesture as the pointer has it now.
#[derive(Clone, Debug)]
enum Gesture {
    /// A shape being drawn or resized, as it would be let go.
    Shape(BoardItem),
    /// Shapes on the move, and how far they are.
    Move(Vec<Id>, (i32, i32)),
}

/// All a frame decides about how one element paints, and what it left for those beneath.
#[derive(Debug, PartialEq)]
struct Got {
    place: (Rect, (f64, f64)),
    natural: Detail,
    route: Route,
    cost: Cost,
    grant: Grant,
    fill: FillLook,
    sets: [Vec<Set>; 2],
    left: Left,
    raised: String,
    by_slot: bool,
    late: Option<Left>,
}

/// One set's price, its dash and the subpaths it keeps.
#[derive(Debug, PartialEq)]
struct Set(u64, u64, [f32; 2], Option<Vec<u32>>);

/// A frame's elements, topmost first.
type Frame = Vec<(Id, Got)>;

fn got(planned: &[Planned<'_>], culls: &Culls) -> Frame {
    let sets = |of: &[Priced]| {
        let set = |p: &Priced| {
            let kept = culls.kept(p.culled).map(<[u32]>::to_vec);
            Set(p.bytes, p.shade, p.dash, kept)
        };
        of.iter().map(set).collect()
    };
    let one = |p: &Planned<'_>| {
        let got = Got {
            place: (p.v.bounds, p.v.origin),
            natural: p.item.detail,
            route: p.route,
            cost: p.cost,
            grant: p.grant,
            fill: p.fill,
            sets: [sets(&p.rough), sets(&p.simple)],
            left: p.left,
            raised: format!("{:?}", p.raised),
            by_slot: p.by_slot,
            late: p.late,
        };
        (p.v.id.clone(), got)
    };
    planned.iter().rev().map(one).collect()
}

fn id(name: &str) -> Id {
    Id::new(name).unwrap()
}

/// `board` as the app opens it: the scene leaves the fill lines out.
fn opened(board: &Board) -> Document {
    let mut loaded = Loaded::empty();
    loaded.board = board.clone();
    let scene = Scene::outline(board, &MEASURE);
    Document::new(loaded, scene)
}

/// The board once `gesture` is let go.
fn released(board: &Board, gesture: &Gesture) -> Board {
    let mut doc = opened(board);
    let edit = match gesture {
        Gesture::Move(ids, (dx, dy)) => Edit::Translate {
            ids: ids.clone(),
            dx: *dx,
            dy: *dy,
        },
        Gesture::Shape(e) => match &e.kind {
            Kind::Rect(b) | Kind::Ellipse(b) | Kind::Diamond(b) if board.get(&e.id).is_some() => {
                Edit::Resize {
                    id: e.id.clone(),
                    geometry: Reshaped::Box {
                        at: b.at,
                        size: b.size,
                    },
                }
            }
            // A pen stroke is compared before release simplifies it, and a line's end as drawn.
            Kind::Rect(_)
            | Kind::Ellipse(_)
            | Kind::Diamond(_)
            | Kind::Line(_)
            | Kind::Arrow(_)
            | Kind::Text(_)
            | Kind::Freedraw(_)
            | _ => return with(board.clone(), [e.clone()]),
        },
    };
    doc.apply(edit, &MEASURE).unwrap();
    doc.board().clone()
}

/// How often the checks met what they are about, so that none passes on views that miss it.
#[derive(Debug, Default)]
struct Met {
    previews: usize,
    /// Previews by detail, dots first.
    details: [usize; 3],
    cut: usize,
    raised: usize,
    late: usize,
    /// Previews raised on the closer price of their cut, and shapes of the board that were.
    closer: [usize; 2],
    /// Frames with an item raised beside the slot's payer: both the board's, the payer a preview,
    /// the raised item one, and both.
    shared: [usize; 4],
    /// Previews with something of the board painted over them.
    beneath: usize,
}

/// Plans the frame of `gesture` over `doc` as the canvas does, through what `kept` holds from the
/// frames before, and counts its previews in `met`.
fn dragged(
    doc: &mut Document,
    gesture: &Gesture,
    view: View,
    kept: &mut Kept,
    met: &mut Met,
) -> Frame {
    let (mut drag, mut drawn) = (None, None);
    let overrides = match gesture {
        Gesture::Shape(e) => {
            let draft = Scene::draft(e, doc.board(), &MEASURE);
            drawn = Some((e.clone(), Arc::new(draft)));
            vec![e.clone()]
        }
        Gesture::Move(ids, (dx, dy)) => {
            doc.select(Selection::from_iter(ids.iter().cloned()));
            drag = Some((f64::from(*dx), f64::from(*dy)));
            move_overrides(doc, *dx, *dy)
        }
    };
    let (scene, board) = (doc.scene(), doc.board());
    let followers = scene.dependents(board, &overrides, &MEASURE);
    frame_of(doc, drag, drawn.as_ref(), &followers, view, kept, met)
}

/// Plans one frame of a gesture as the canvas does: the selection moved by `drag`, and `drawn` and
/// `followers` in place of their originals.
fn frame_of(
    doc: &Document,
    drag: Option<(f64, f64)>,
    drawn: Option<&(BoardItem, Arc<Draft>)>,
    followers: &[(Id, Draft)],
    view: View,
    kept: &mut Kept,
    met: &mut Met,
) -> Frame {
    let (scene, board) = (doc.scene(), doc.board());
    let hidden = drawn.iter().map(|(e, _)| e.id.clone());
    let hidden = hidden.chain(followers.iter().map(|(id, _)| id.clone()));
    let mut previews = Previews::of(scene, board, followers, drawn);
    let planned = super::super::plan(
        scene,
        board,
        view,
        drag.map(|offset| (offset, doc.selection())),
        &hidden.collect(),
        &mut previews,
        &mut kept.prices,
        &mut kept.fills,
        &mut kept.cuts,
    );
    if let Some(second) = planned.iter().find(|p| is_shared(p)) {
        let payer = planned.iter().find(|p| p.by_slot).unwrap();
        let [payer, second] = [payer, second].map(|p| usize::from(p.preview.is_some()));
        met.shared[payer + 2 * second] += 1;
    }
    for (at, p) in planned.iter().enumerate() {
        let e = p.preview.or_else(|| board.get(p.v.id)).unwrap();
        met.closer[usize::from(p.preview.is_none())] +=
            usize::from(on_the_closer_price(p, e, view));
        if p.preview.is_none() {
            continue;
        }
        met.previews += 1;
        met.details[usize::from(super::replay::rank(p.grant.detail))] += 1;
        met.cut += usize::from(p.route == Route::Cut);
        met.raised += usize::from(p.raised.is_some());
        met.late += usize::from(p.late.is_some());
        met.beneath += usize::from(planned[at..].iter().any(|over| over.preview.is_none()));
    }
    got(&planned, kept.prices.culls())
}

/// `board` planned afresh with nothing held from before.
fn fresh(board: &Board, view: View) -> Frame {
    let (scene, mut kept) = (Scene::outline(board, &MEASURE), Kept::default());
    let planned = super::super::plan(
        &scene,
        board,
        view,
        None,
        &BTreeSet::new(),
        &mut Previews::default(),
        &mut kept.prices,
        &mut kept.fills,
        &mut kept.cuts,
    );
    got(&planned, kept.prices.culls())
}

/// Holds a frame of a gesture to the frame after its release, element by element.
fn same(at: &str, during: &Frame, after: &Frame) {
    let ids = |f: &Frame| f.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(during), ids(after), "{at}: what shows, in what order");
    for ((id, during), (_, after)) in during.iter().zip(after) {
        assert_eq!(during, after, "{at}: {id}");
    }
}

impl Met {
    /// Holds each of `steps`, frames of one gesture over `board`, to the frame after letting go
    /// there. They share the board's stores, which a still frame filled first.
    fn check(&mut self, name: &str, board: &Board, steps: &[Gesture], view: View) {
        let (mut doc, mut kept) = (opened(board), Kept::default());
        let still = Gesture::Move(Vec::new(), (0, 0));
        dragged(&mut doc, &still, view, &mut kept, self);
        for (n, step) in steps.iter().enumerate() {
            let during = dragged(&mut doc, step, view, &mut kept, self);
            let after = fresh(&released(board, step), view);
            let at = format!(
                "{name}, step {n}, zoom {} x{}",
                view.camera.zoom, view.scale
            );
            same(&at, &during, &after);
        }
    }

    /// `check` at fit, in the middle and far in on `corner`, at both device scales.
    fn everywhere(&mut self, name: &str, board: &Board, steps: &[Gesture], corner: (f64, f64)) {
        let scene = Scene::outline(board, &MEASURE);
        for scale in [1.0, 2.0] {
            let fit = Framing::default().camera_for(scene.bounds(), CANVAS);
            let whole = View {
                camera: fit,
                ..centred(CANVAS, scale, 1.0, corner)
            };
            self.check(name, board, steps, whole);
            for zoom in [(fit.zoom * 30.0).sqrt(), 30.0] {
                self.check(name, board, steps, centred(CANVAS, scale, zoom, corner));
            }
        }
    }
}

/// `e` stretched by `percent` along each axis from its top left corner; for a line or a free arrow
/// end, its last point as far again. None for what no handle reshapes.
fn stretched(e: &BoardItem, percent: (i32, i32)) -> Option<Gesture> {
    let mut e = e.clone();
    let grown = |v: i32, by: i32| (i64::from(v) * i64::from(by) / 100) as i32;
    match &mut e.kind {
        Kind::Rect(b) | Kind::Ellipse(b) | Kind::Diamond(b) => {
            b.size = Side::new(
                grown(b.size.w, percent.0).max(1),
                grown(b.size.h, percent.1).max(1),
            );
        }
        Kind::Line(p) => {
            let last = p.points.last_mut()?;
            *last = At::new(grown(last.x, percent.0), grown(last.y, percent.1));
        }
        Kind::Arrow(a) => {
            let ArrowEnd::Free(p) = &mut a.to else {
                return None;
            };
            *p = At::new(p.x + percent.0, p.y - percent.1);
        }
        Kind::Text(_) | Kind::Freedraw(_) | _ => return None,
    }
    Some(Gesture::Shape(e))
}

/// Three sizes one resize passes through: two keep the top left corner, so the origin stays, and
/// the last pulls a box's corner off it.
fn resize(e: &BoardItem) -> Vec<Gesture> {
    let sizes = [(137, 121), (74, 88)];
    let mut steps: Vec<_> = sizes
        .into_iter()
        .filter_map(|by| stretched(e, by))
        .collect();
    let mut e = e.clone();
    if let Kind::Rect(b) | Kind::Ellipse(b) | Kind::Diamond(b) = &mut e.kind {
        b.at = At::new(b.at.x - 13, b.at.y - 7);
        b.size = Side::new(b.size.w + 13, b.size.h + 7);
        steps.push(Gesture::Shape(e));
    }
    steps
}

fn width(board: &Board, id: &Id) -> i32 {
    match &board.get(id).unwrap().kind {
        Kind::Rect(b) | Kind::Ellipse(b) | Kind::Diamond(b) => b.size.w,
        Kind::Line(_) | Kind::Arrow(_) | Kind::Text(_) | Kind::Freedraw(_) | _ => 0,
    }
}

fn arrow(name: &str, from: ArrowEnd, to: ArrowEnd, dash: Dash) -> BoardItem {
    let mut e = boxed(name, (0, 0), (10, 10), None, 10);
    e.kind = Kind::Arrow(Arrow::new(from, to));
    e.stroke.dash = dash;
    e
}

fn on(target: &str, x: u16, y: u16) -> ArrowEnd {
    ArrowEnd::Bound {
        target: id(target),
        anchor: Anchor::new(x, y),
    }
}

/// A hatched hub, `count` arrows from it to a ring of `radius` and small shapes over them all.
fn hub(count: usize, radius: f64, dash: Dash) -> Board {
    let spoke = |i: usize| {
        let turn = i as f64 / count as f64 * std::f64::consts::TAU;
        let to = At::new((turn.cos() * radius) as i32, (turn.sin() * radius) as i32);
        arrow(
            &format!("b{i:05}"),
            on("a", 5000, 5000),
            ArrowEnd::Free(to),
            dash,
        )
    };
    let over = (0..40).map(|i| {
        let at = (-900 + 230 * (i % 8), -500 + 210 * (i / 8));
        boxed(&format!("c{i:02}"), at, (190, 170), HACHURE, 10)
    });
    let hub = boxed("a", (-100, -100), (200, 200), CROSS, 10);
    with(with(with(Board::new(), [hub]), (0..count).map(spoke)), over)
}

/// A new shape gets a paint key above every other's.
fn on_top(board: &Board, mut e: BoardItem) -> BoardItem {
    e.z = board.next_z().unwrap();
    e
}

/// A pen stroke of `count` points that crosses itself all over a square of `side`.
fn scribble(count: usize, side: f64) -> BoardItem {
    let mut e = boxed("ink", (0, 0), (10, 10), None, 20);
    let points = (0..count).map(|k| {
        let t = std::f64::consts::TAU * k as f64 / count as f64;
        let at = |turns: f64| (side * 5.0 * (turns * t).sin()).round() as i32;
        At::new(at(3.0), at(4.0))
    });
    e.kind = Kind::Freedraw(Line::new(At::new(0, 0), points.collect()));
    e
}

#[test]
fn a_resize_grants_what_its_release_grants_on_every_fixture() {
    let mut met = Met::default();
    for (name, board) in fixtures() {
        let items: Vec<_> = board.paint_order().cloned().collect();
        // Room to grow within the coordinate range, or the board refuses the release.
        let room = |e: &BoardItem| {
            let b = Scene::draft(e, &board, &MEASURE).bounds;
            [b.x0, b.y0, b.x1, b.y1].iter().all(|v| v.abs() < 5e6)
        };
        let fit = |e: &&BoardItem| !resize(e).is_empty() && room(e);
        let shapes: Vec<_> = items.iter().filter(fit).collect();
        // The large boards plan slowly unoptimised, so they get fewer shapes.
        let tries = if items.len() > 2000 { 1 } else { 3 };
        for e in shapes.iter().step_by(shapes.len().div_ceil(tries).max(1)) {
            let b = Scene::draft(e, &board, &MEASURE).bounds;
            let name = format!("{name} {}", e.id);
            met.everywhere(&name, &board, &resize(e), (b.x0, b.y0));
        }
    }
    assert!(met.previews > 0 && met.beneath > 0, "{met:?}");
}

#[test]
fn a_large_hatched_box_resizes_as_it_is_let_go() {
    let mut met = Met::default();
    let mark = |name: &str, at| boxed(name, (at, at), (8, 8), None, 10);
    let rows = (0..12).map(|i| {
        let at = (-300 + 40 * i, -200 + 25 * i);
        boxed(&format!("a{i:02}"), at, (260, 180), HACHURE, 10)
    });
    for (name, board) in [
        ("alone", cross_box()),
        ("over six", with(cross_box(), six((-1900, -1900)))),
        ("over a row", with(cross_box(), rows)),
        ("under a mark", with(cross_box(), [mark("t", -2004)])),
        (
            "under two",
            with(cross_box(), [mark("t", -2004), mark("u", -4)]),
        ),
    ] {
        let c = board.get(&id("c")).unwrap().clone();
        for corner in [(-2000.0, -2000.0), (0.0, 0.0), (740.0, 420.0)] {
            met.everywhere(name, &board, &resize(&c), corner);
        }
    }
    let all = met.cut > 0 && met.raised > 0 && met.late > 0 && met.beneath > 0;
    assert!(all, "{met:?}");
}

#[test]
fn random_boards_resize_and_move_as_they_are_let_go() {
    let mut met = Met::default();
    for n in 0..12 {
        let mut r = Random(SEED * 1_000_003 + n);
        let mut board = random_board(&mut r, n % 6 == 5);
        let ids: Vec<Id> = board.elements().map(|e| e.id.clone()).collect();
        // Arrows bound at one end or both, in among the shapes in paint order.
        for i in 0..r.within(5, 60) {
            let from = ids[r.within(0, ids.len() as i32) as usize].clone();
            let to = ids[r.within(0, ids.len() as i32) as usize].clone();
            let dash = r.pick(&[Dash::Solid, Dash::Dashed, Dash::Dotted]);
            let free = ArrowEnd::Free(At::new(r.within(-1900, 1900), r.within(-1900, 1900)));
            let end = if from == to || r.within(0, 2) == 0 {
                free
            } else {
                on(to.as_str(), 2500, 5000)
            };
            let name = format!("{}x{i}", r.pick(&["a", "c", "e", "g"]));
            let e = arrow(&name, on(from.as_str(), 7000, 3000), end, dash);
            board.insert(e).unwrap();
        }
        for view in 0..3 {
            let zoom = 0.2 * 150_f64.powf(f64::from(r.within(0, 100)) / 100.0);
            let centre = [0; 2].map(|_| f64::from(r.within(-2200, 2200)));
            let scale = r.pick(&[1.0, 2.0]);
            let view_of = centred(CANVAS, scale, zoom, (centre[0], centre[1]));
            // One shape of any size, and one that may take a cut.
            let large = ids.iter().find(|i| width(&board, i) >= 1500).unwrap();
            let any = &ids[r.within(0, ids.len() as i32) as usize];
            let name = format!("random board {n}, view {view}");
            for which in [large, any] {
                let steps = resize(board.get(which).unwrap());
                met.check(&format!("{name}, {which}"), &board, &steps, view_of);
            }
            let some = ids.iter().step_by(3).cloned().collect::<Vec<_>>();
            let by = (r.within(-400, 400), r.within(-400, 400));
            let steps = [(by.0 / 2, by.1 / 2), by].map(|by| Gesture::Move(some.clone(), by));
            met.check(&name, &board, &steps, view_of);
        }
    }
    let all = met.cut > 0 && met.beneath > 0 && met.details.iter().all(|n| *n > 0);
    assert!(all, "{met:?}");
}

#[test]
fn a_thousand_followers_beneath_other_shapes_take_what_release_leaves_them() {
    let mut met = Met::default();
    for dash in [Dash::Solid, Dash::Dotted] {
        let board = hub(1000, 2000.0, dash);
        let hub = board.get(&id("a")).unwrap().clone();
        let steps = resize(&hub);
        met.everywhere("resized hub", &board, &steps, (-100.0, -100.0));
        let steps = [(30, 40), (-250, 90)].map(|by| Gesture::Move(vec![id("a")], by));
        met.everywhere("moved hub", &board, &steps, (0.0, 0.0));
    }
    let [dots, _, full] = met.details;
    assert!(dots > 0 && full > 0 && met.beneath > 0, "{met:?}");
}

#[test]
fn a_new_shape_is_granted_on_top_as_it_is_let_go() {
    let mut met = Met::default();
    for (name, board) in [
        ("empty", Board::new()),
        ("box", with(cross_box(), six((0, 0)))),
        ("grid", grid("grid-1000.board")),
        ("small stacked", stacked_hachure_boxes(1000)),
    ] {
        let sizes = [(3, 2), (40, 30), (900, 700), (4000, 4000), (9000, 9000)];
        let drawn =
            |(w, h)| Gesture::Shape(on_top(&board, boxed("n", (-50, -50), (w, h), CROSS, 10)));
        met.everywhere(name, &board, &sizes.map(drawn), (-50.0, -50.0));
        let strokes = [1, 2, 300, 10_000]
            .map(|count| Gesture::Shape(on_top(&board, scribble(count, 1500.0))));
        met.everywhere(name, &board, &strokes, (0.0, 0.0));
        let free = |x, y| ArrowEnd::Free(At::new(x, y));
        let line = [(0, 0), (1200, 700)].map(|(x, y)| {
            let e = arrow("n", free(0, 0), free(x, y), Dash::Dotted);
            Gesture::Shape(on_top(&board, e))
        });
        met.everywhere(name, &board, &line, (0.0, 0.0));
    }
    assert!(met.cut > 0 && met.details.iter().all(|n| *n > 0), "{met:?}");
}

/// Where a box alone is hatched only on its cut's closer price, looked at in the pass or after it,
/// it is through a drag as well, pulled or moved.
#[test]
fn a_box_hatched_on_the_closer_price_is_dragged_as_it_is_let_go() {
    let (mut pass, mut late) = (Met::default(), Met::default());
    let alone = cross_box();
    let c = alone.get(&id("c")).unwrap();
    let mut steps = resize(c);
    let moves = [(30, 40), (-250, 90)].map(|by| Gesture::Move(vec![id("c")], by));
    steps.extend(moves.clone());
    for view in lost_views() {
        pass.check("alone", &alone, &steps, view);
    }
    let (under, view) = late_on_the_closer_price();
    let mut steps = resize(under.get(&id("c")).unwrap());
    steps.extend(moves);
    late.check("under squares", &under, &steps, view);
    for met in [&pass, &late] {
        assert!(met.closer.iter().all(|n| *n > 0), "{met:?}");
    }
    assert!(pass.late == 0 && late.late > 0, "{pass:?} {late:?}");
}

/// The same for a box beneath one that the late look finds and the slot cannot pay for.
#[test]
fn a_box_hatched_last_under_another_is_dragged_as_it_is_let_go() {
    let mut met = Met::default();
    let (board, view) = under_a_failed_late_look();
    let mut steps = resize(board.get(&id("b")).unwrap());
    steps.extend([(30, 40), (-250, 90)].map(|by| Gesture::Move(vec![id("b")], by)));
    met.check("under another", &board, &steps, view);
    assert!(met.closer.iter().all(|n| *n > 0), "{met:?}");
    assert!(met.late == 0 && met.beneath > 0, "{met:?}");
}

#[test]
fn a_box_with_too_much_line_for_the_slot_is_dragged_as_it_is_let_go() {
    let mut met = Met::default();
    let (board, view) = too_much_line();
    let c = board.elements().next().unwrap();
    let mut steps = resize(c);
    steps.extend([(30, 40), (-250, 90)].map(|by| Gesture::Move(vec![c.id.clone()], by)));
    met.check("too much line", &board, &steps, view);
    assert!(met.previews > 0 && met.closer == [0, 0], "{met:?}");
    assert!(
        met.details[1] > 0,
        "an outline while it is dragged: {met:?}"
    );
}

/// Of two boxes hatched together each is pulled as it is let go, whether the slot pays for it or it
/// is raised beside the payer, and so are both when they move.
#[test]
fn boxes_hatched_together_are_dragged_as_they_are_let_go() {
    let mut met = Met::default();
    for (name, board, view) in together() {
        let ids: Vec<Id> = board.elements().map(|e| e.id.clone()).collect();
        let still = [Gesture::Move(Vec::new(), (0, 0))];
        met.check(name, &board, &still, view);
        let moves = |ids: &[Id]| [(3, 4), (-25, 9)].map(|by| Gesture::Move(ids.to_vec(), by));
        met.check(name, &board, &moves(&ids), view);
        for id in &ids {
            let e = board.get(id).unwrap();
            // A pixel or so first, then as far as every other resize here goes.
            let mut near = e.clone();
            if let Kind::Rect(b) = &mut near.kind {
                b.size = Side::new(b.size.w + 1, b.size.h - 1);
            }
            let mut steps = vec![Gesture::Shape(e.clone()), Gesture::Shape(near)];
            steps.extend(resize(e));
            steps.extend(moves(std::slice::from_ref(id)));
            met.check(&format!("{name} {id}"), &board, &steps, view);
        }
    }
    let [board, payer, second, _] = met.shared;
    assert!(board > 0 && payer > 0 && second > 0, "{met:?}");
}

/// The same with both boxes drawn as previews, whose ranks and cuts are not the board's.
#[test]
fn previews_hatched_together_are_granted_what_the_board_would_be() {
    let mut met = Met::default();
    for (name, board, view) in together() {
        let doc = opened(&board);
        let draft = |e: &BoardItem| Scene::draft(e, &board, &MEASURE);
        for e in board.elements() {
            let drawn = (e.clone(), Arc::new(draft(e)));
            let others = board.elements().filter(|other| other.id != e.id);
            let others: Vec<_> = others.map(|o| (o.id.clone(), draft(o))).collect();
            let mut kept = Kept::default();
            let during = frame_of(&doc, None, Some(&drawn), &others, view, &mut kept, &mut met);
            same(&format!("{name} {}", e.id), &during, &fresh(&board, view));
        }
    }
    assert_eq!(met.shared, [0, 0, 0, 2 * together().count()], "{met:?}");
}

/// What is granted on the closer price hangs on the view alone, not on the frames before it.
#[test]
fn a_frame_on_the_closer_price_is_the_same_whatever_came_before() {
    let (under, rim) = late_on_the_closer_price();
    let still = Gesture::Move(Vec::new(), (0, 0));
    for (name, board, views) in [
        ("alone", cross_box(), lost_views()),
        ("under squares", under, vec![rim; 2]),
    ] {
        let (mut doc, mut kept) = (opened(&board), Kept::default());
        let mut met = Met::default();
        for view in views {
            let mut near = [view; 6];
            // Panned there and back, repainted, zoomed out to where the first price does, and back.
            near[1].camera.pan(1.0, 0.0);
            let out = view.camera.zoom * 0.5;
            let middle = (view.viewport.0 / 2.0, view.viewport.1 / 2.0);
            near[4].camera.zoom_about(middle, out / view.camera.zoom);
            for (n, view) in near.into_iter().enumerate() {
                let now = dragged(&mut doc, &still, view, &mut kept, &mut met);
                let at = format!("{name}, frame {n}, zoom {}", view.camera.zoom);
                same(&at, &now, &fresh(&board, view));
            }
        }
        let [_, closer] = met.closer;
        assert!(closer >= 10, "{name}: {closer}");
    }
}

/// The case that froze: a 4000 box pulled by its corner, far in.
#[test]
fn a_large_box_resized_far_in_paints_its_cut() {
    let board = cross_box();
    let mut kept = Kept::default();
    let mut e = board.get(&id("c")).unwrap().clone();
    if let Kind::Rect(b) = &mut e.kind {
        b.size = Side::new(3990, 3990);
    }
    let view = centred(CANVAS, 2.0, 30.0, (1990.0, 1990.0));
    let mut doc = opened(&board);
    let frame = dragged(
        &mut doc,
        &Gesture::Shape(e),
        view,
        &mut kept,
        &mut Met::default(),
    );
    let (_, box_) = &frame[0];
    assert_eq!((box_.grant.detail, box_.route), (Detail::Full, Route::Cut));
    assert!(box_.cost.full < 1 << 20, "{} bytes", box_.cost.full);
}

/// Two sizes of a resize with one origin, and the same shape as the board has it: what one frame
/// worked out must not reach the next, nor fill the board's own stores.
#[test]
fn a_drag_leaves_nothing_in_the_boards_stores() {
    let board = with(
        hub(50, 900.0, Dash::Solid),
        [boxed("d", (0, 0), (4000, 4000), CROSS, 10)],
    );
    let view = centred(CANVAS, 2.0, 3.0, (0.0, 0.0));
    let (mut doc, mut kept, mut met) = (opened(&board), Kept::default(), Met::default());
    let still = Gesture::Move(Vec::new(), (0, 0));
    let before = dragged(&mut doc, &still, view, &mut kept, &mut met);
    let held = (kept.prices.len(), kept.prices.records());
    for name in ["a", "d"] {
        for step in resize(board.get(&id(name)).unwrap()) {
            dragged(&mut doc, &step, view, &mut kept, &mut met);
            let now = (kept.prices.len(), kept.prices.records());
            assert_eq!(now, held, "prices held after a step of {name}");
            let cuts = kept.cuts.len();
            assert!(cuts <= 1 + 40, "{cuts} cuts held");
        }
    }
    assert!(met.cut > 0 && met.previews > 50, "{met:?}");
    let after = dragged(&mut doc, &still, view, &mut kept, &mut met);
    assert_eq!(
        before, after,
        "the board as it was, after an abandoned drag"
    );
}

#[test]
fn a_preview_outside_the_view_is_dropped() {
    let board = with(
        hub(8, 9000.0, Dash::Solid),
        [boxed("d", (5000, 0), (300, 300), CROSS, 10)],
    );
    let view = centred(CANVAS, 1.0, 1.0, (0.0, 0.0));
    let mut doc = opened(&board);
    let mut shown = |g: &Gesture| -> BTreeMap<Id, Got> {
        let (mut kept, mut met) = (Kept::default(), Met::default());
        dragged(&mut doc, g, view, &mut kept, &mut met)
            .into_iter()
            .collect()
    };
    let d = board.get(&id("d")).unwrap();
    for step in resize(d) {
        assert!(!shown(&step).contains_key(&id("d")));
    }
    // Eight spokes leave the hub, which is on the canvas, and then the hub is dragged off it.
    let near = shown(&Gesture::Move(vec![id("a")], (10, 0)));
    assert_eq!(
        near.keys().filter(|i| i.as_str().starts_with('b')).count(),
        8
    );
    let far = shown(&Gesture::Move(vec![id("a")], (9000, 0)));
    let spokes = far.keys().filter(|i| i.as_str().starts_with('b')).count();
    assert!(spokes < 8 && !far.contains_key(&id("a")), "{spokes} spokes");
}

/// Everything a frame grants, previews among it, comes out of one budget.
#[test]
fn followers_and_the_board_share_one_budget() {
    let board = hub(3500, 2000.0, Dash::Dotted);
    for (zoom, scale) in [(0.18, 1.0), (0.18, 2.0), (4.0, 2.0)] {
        let view = centred(CANVAS, scale, zoom, (0.0, 0.0));
        let (mut doc, mut met) = (opened(&board), Met::default());
        let moved = Gesture::Move(vec![id("a")], (25, 10));
        let frame = dragged(&mut doc, &moved, view, &mut Kept::default(), &mut met);
        assert_eq!(
            met.previews,
            frame
                .iter()
                .filter(|(i, _)| i.as_str().starts_with('b'))
                .count()
        );
        let paid = |full: fn(&Cost) -> u64, simple: fn(&Cost) -> u64| -> u64 {
            let of = |(_, g): &(Id, Got)| match g.grant.detail {
                Detail::Full => full(&g.cost),
                Detail::Simple => simple(&g.cost),
                Detail::Dot | _ => 0,
            };
            frame.iter().map(of).sum()
        };
        let bytes = paid(|c| c.full, |c| c.simple);
        assert!(
            bytes <= PATH_BYTES_MAX,
            "{bytes} bytes at zoom {zoom} x{scale}"
        );
        let shade = paid(|c| c.full_shade, |c| c.simple_shade);
        assert!(
            shade <= SHADE_MAX + SHADE_SOLO_MAX,
            "{shade} at zoom {zoom}"
        );
    }
}

/// The canvas's own tools, with every way a box can turn over and an arrow's end pulled loose.
#[test]
fn a_gesture_by_hand_paints_as_it_is_let_go() {
    let two = |name: &str, x| boxed(name, (x, -60), (200, 120), HACHURE, 10);
    let board = with(
        Board::new(),
        [
            boxed("a", (-2500, -2500), (5000, 5000), CROSS, 10),
            two("m", -400),
            two("n", 400),
            arrow("o", on("m", 10_000, 3000), on("n", 0, 7000), Dash::Dashed),
            arrow(
                "p",
                on("m", 5000, 5000),
                ArrowEnd::Free(At::new(0, 400)),
                Dash::Solid,
            ),
            boxed("q", (-450, 0), (900, 30), Some(FillStyle::Solid), 10),
        ],
    );
    let select = ToolKind::Select;
    let mut met = Met::default();
    for (kind, picked, from, to) in [
        (select, "m", (-404.0, -64.0), (100.0, 200.0)),
        (select, "m", (-196.0, 64.0), (-700.0, 90.0)),
        (select, "m", (-196.0, 64.0), (-150.0, -300.0)),
        (select, "m", (-300.0, -40.0), (-333.0, 151.0)),
        (select, "p", (0.0, 400.0), (-90.0, 700.0)),
        (select, "a", (2504.0, 2504.0), (1900.0, 2300.0)),
        (ToolKind::Rect, "", (-90.0, -90.0), (600.0, 300.0)),
        (ToolKind::Ellipse, "", (500.0, 280.0), (-600.0, -300.0)),
        (ToolKind::Line, "", (-90.0, -200.0), (600.0, 300.0)),
        (ToolKind::Arrow, "", (-100.0, 300.0), (90.0, -300.0)),
    ] {
        let mut doc = opened(&board);
        let mut tools = Tools::new(Rng::seeded(472));
        tools.set(kind, &doc);
        let ids = Id::new(picked).into_iter();
        doc.select(ids.collect());
        let (button, shift, no_bind) = (Button::Left, false, true);
        let down = Pointer::Down {
            at: from,
            button,
            shift,
            no_bind,
        };
        tools.pointer(&doc, down, 1.0, &MEASURE);
        let view = centred(CANVAS, 2.0, 1.0, (0.0, 0.0));
        let mut kept = Kept::default();
        let mut during = Vec::new();
        for part in [0.3, 0.7, 1.0] {
            let along = |a: f64, b: f64| a + (b - a) * part;
            let at = (along(from.0, to.0), along(from.1, to.1));
            let held = Pointer::Move {
                at,
                held: true,
                shift,
                no_bind,
            };
            tools.pointer(&doc, held, 1.0, &MEASURE);
            let drag = tools.preview().map(|(x, y)| (f64::from(x), f64::from(y)));
            let drawn = drafted(&tools, &doc, &MEASURE);
            let follow = following(&tools, &doc, &MEASURE);
            assert!(drag.is_some() || drawn.is_some(), "{kind:?} {picked}");
            let drawn = drawn.as_ref();
            during = frame_of(&doc, drag, drawn, &follow, view, &mut kept, &mut met);
        }
        let up = Pointer::Up { at: to, button };
        let Effect::Commit(edit) = tools.pointer(&doc, up, 1.0, &MEASURE) else {
            panic!("{kind:?} {picked} commits");
        };
        assert!(doc.apply(edit, &MEASURE).unwrap());
        same(
            &format!("{kind:?} {picked} to {to:?}"),
            &during,
            &fresh(doc.board(), view),
        );
    }
    assert!(met.previews > 40, "{met:?}");
}
