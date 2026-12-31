//! Boards that reach every way a frame can hand out its slot, and the views worth pinning.

use placemat_core::board::{Boxed, Dash, Fill, Kind};

use super::hatch_cut::{CANVAS, LARGE, Shaped, at_notch, centred, on_every_core, painted};
use super::replay::{Asked, Checked, Seen, TALL, with};
use super::slot_price::lost_views;
use super::*;
use crate::viewer::budget::SHADE_SLOT_CUT_MAX;

pub(super) const CROSS: Option<FillStyle> = Some(FillStyle::CrossHatch);
pub(super) const HACHURE: Option<FillStyle> = Some(FillStyle::Hachure);
const SOLID: Option<FillStyle> = Some(FillStyle::Solid);

/// A rect with a stroke of `tenths`, an outline when `style` is None.
pub(super) fn boxed(
    id: &str,
    at: (i32, i32),
    size: (i32, i32),
    style: Option<FillStyle>,
    tenths: u16,
) -> BoardItem {
    let shaped = Shaped {
        at,
        size,
        style: style.unwrap_or(FillStyle::Solid),
        tenths,
    };
    let mut e = shaped.item(id);
    if let (None, Kind::Rect(b)) = (style, &mut e.kind) {
        b.fill = Fill::None;
    }
    e
}

/// The 4000 box about the origin: the background of every board here.
pub(super) fn background(style: FillStyle, dash: Dash, tenths: u16) -> Board {
    let mut e = boxed("c", (-2000, -2000), (4000, 4000), Some(style), tenths);
    e.stroke.dash = dash;
    with(Board::new(), [e])
}

pub(super) fn cross_box() -> Board {
    background(FillStyle::CrossHatch, Dash::Solid, 10)
}

/// Six small outlines about `at`, beneath the background.
pub(super) fn six(at: (i32, i32)) -> impl Iterator<Item = BoardItem> {
    let place = move |i| (at.0 - 30 + 8 * i, at.1 - 20 + 5 * i);
    (0..6).map(move |i| boxed(&format!("a{i}"), place(i), (24, 16), None, 10))
}

/// Numbers that look random and are the same in every run: SplitMix64.
pub(super) struct Random(pub(super) u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// From `lo` up to but not including `hi`.
    pub(super) fn within(&mut self, lo: i32, hi: i32) -> i32 {
        let span = u64::try_from(hi - lo).unwrap();
        lo + i32::try_from(self.next() % span).unwrap()
    }

    pub(super) fn pick<T: Copy>(&mut self, of: &[T]) -> T {
        of[(self.next() % of.len() as u64) as usize]
    }
}

pub(super) const SHAPES: [fn(Boxed) -> Kind; 3] = [Kind::Rect, Kind::Ellipse, Kind::Diamond];

/// `e`, a rect, drawn as `shape` draws its body.
pub(super) fn shaped(mut e: BoardItem, shape: fn(Boxed) -> Kind) -> BoardItem {
    if let Kind::Rect(body) = e.kind {
        e.kind = shape(body);
    }
    e
}

/// One to three large hatched shapes among small ones of every fill, dash and width, some of them
/// labelled, in random paint order.
pub(super) fn random_board(r: &mut Random, crowded: bool) -> Board {
    let styles = [None, SOLID, HACHURE, CROSS, Some(FillStyle::Zigzag)];
    let dashes = [Dash::Solid, Dash::Solid, Dash::Dashed, Dash::Dotted];
    let large = r.within(1, 4);
    let small = if crowded {
        r.within(400, 1200)
    } else {
        r.within(4, 80)
    };
    let mut board = Board::new();
    for i in 0..large + small {
        let id = format!("{}{i:04}", r.pick(&["a", "b", "c", "d", "e", "f"]));
        let mut e = if i < large {
            let size = (r.within(1500, 4001), r.within(1500, 4001));
            let at = (r.within(-300, 300), r.within(-300, 300));
            let at = (at.0 - size.0 / 2, at.1 - size.1 / 2);
            boxed(
                &id,
                at,
                size,
                r.pick(&styles[2..]),
                r.pick(&[10, 10, 20, 40]),
            )
        } else {
            let size = (r.within(20, 700), r.within(20, 700));
            let at = (r.within(-1900, 1300), r.within(-1900, 1300));
            boxed(&id, at, size, r.pick(&styles), r.pick(&[5, 10, 20, 40, 80]))
        };
        if let Kind::Rect(b) = &mut e.kind
            && i >= large
            && r.within(0, 3) == 0
        {
            b.label = Some("A label of some words".to_owned());
        }
        e.stroke.dash = r.pick(&dashes);
        board.insert(shaped(e, r.pick(&SHAPES))).unwrap();
    }
    board
}

/// The seed of every random board and view.
pub(super) const SEED: u64 = 470;

/// Checks `views` random views of the `n`th random board; every sixth board is crowded.
fn random(seen: &mut Seen, n: u64, views: usize) {
    let mut r = Random(SEED * 1_000_003 + n);
    let board = random_board(&mut r, n % 6 == 5);
    let scene = Scene::build(&board, &MEASURE);
    let of = Scene::build(&cross_box(), &MEASURE);
    for view in 0..views {
        let (canvas, scale) = (r.pick(&[CANVAS, TALL]), r.pick(&[1.0, 2.0]));
        let zoom = at_notch(&of, canvas, scale, r.within(0, 55)).camera.zoom;
        let centre = [0; 2].map(|_| f64::from(r.within(-2200, 2200)));
        let view_of = centred(canvas, scale, zoom, (centre[0], centre[1]));
        let name = format!("random board {n}, view {view}");
        seen.check(&name, &scene, &board, view_of);
    }
}

/// Backgrounds whose outline costs little or much, over twelve shapes and over 300 outlines.
fn over_small_shapes(seen: &mut Seen, every: usize) {
    let row = |style| {
        let place = |i| (-300 + 40 * i, -200 + 25 * i);
        (0..12).map(move |i| boxed(&format!("a{i:02}"), place(i), (260, 180), style, 10))
    };
    let tight = || {
        let place = |i| (-60 + i % 20, -40 + i / 20);
        (0..300).map(move |i| boxed(&format!("a{i:03}"), place(i), (110, 70), None, 10))
    };
    let mut boards = Vec::new();
    for (dash, tenths) in [
        (Dash::Solid, 10),
        (Dash::Dashed, 10),
        (Dash::Dotted, 10),
        (Dash::Solid, 80),
        (Dash::Dotted, 80),
    ] {
        for style in [FillStyle::Hachure, FillStyle::CrossHatch] {
            let bg = background(style, dash, tenths);
            boards.push(("over 12 outlines", with(bg.clone(), row(None))));
            boards.push(("over 12 hatched", with(bg.clone(), row(HACHURE))));
            boards.push(("over 300 outlines", with(bg, tight())));
        }
    }
    seen.sweep(&boards, every);
}

/// `above` and `below` squares strewn over what `view` shows of the cross-hatched box.
fn crowd(view: View, side: i32, style: Option<FillStyle>, above: i32, below: i32) -> Board {
    let (w, h) = (
        view.viewport.0 / view.camera.zoom,
        view.viewport.1 / view.camera.zoom,
    );
    let (o, s) = (view.camera.origin, f64::from(side));
    let strewn = (0..above + below).map(|i| {
        let along = |step: f64| (f64::from(i) * step).fract();
        let x = o.0 + 0.1 * w + along(0.618_034) * (0.8 * w - s).max(1.0);
        let y = o.1 + 0.1 * h + along(0.754_877) * (0.8 * h - s).max(1.0);
        let at = [x, y].map(|v| v.clamp(-1900.0, 1900.0 - s) as i32);
        let id = format!("{}{i:05}", if i < above { "t" } else { "a" });
        boxed(&id, (at[0], at[1]), (side, side), style, 10)
    });
    with(cross_box(), strewn)
}

/// Every `every`th of 360 crowds of 300 to 1,600 shapes about the box.
fn crowds(seen: &mut Seen, every: usize) {
    let of = Scene::build(&cross_box(), &MEASURE);
    let mut layouts = Vec::new();
    for (canvas, scale, notch) in [
        (CANVAS, 1.0, 0),
        (CANVAS, 1.0, 14),
        (CANVAS, 1.0, 52),
        (CANVAS, 2.0, 5),
        (TALL, 2.0, 7),
    ] {
        for side in [60, 150, 200, 300, 450, 700] {
            for style in [None, SOLID, HACHURE, CROSS] {
                for (above, below) in [(1500, 0), (300, 0), (100, 1500)] {
                    let view = at_notch(&of, canvas, scale, notch);
                    layouts.push((view, side, style, above, below));
                }
            }
        }
    }
    for (view, side, style, above, below) in layouts.into_iter().step_by(every) {
        let board = crowd(view, side, style, above, below);
        let scene = Scene::build(&board, &MEASURE);
        let zoom = view.camera.zoom;
        let name = format!("{above} and {below} of {side} {style:?} at {zoom}");
        seen.check(&name, &scene, &board, view);
    }
}

#[test]
fn a_frame_keeps_its_guarantees_on_random_boards() {
    let mut seen = Seen::default();
    (0..12).for_each(|n| random(&mut seen, n, 6));
    assert!(seen.first > 0 && seen.later > 0, "{seen:?}");
}

#[test]
fn a_frame_keeps_its_guarantees_over_small_shapes() {
    let mut seen = Seen::default();
    over_small_shapes(&mut seen, 73);
    assert!(seen.pool_cuts > 0 && seen.later > 0, "{seen:?}");
}

/// A cache with no room prices what crosses the canvas whole. The guarantees speak of the prices
/// as they are, so they hold there too.
#[test]
fn a_frame_keeps_its_guarantees_on_a_full_price_cache() {
    let mut seen = Seen::full_cache();
    (0..6).for_each(|n| random(&mut seen, n, 6));
    over_small_shapes(&mut seen, 211);
    seen.stacks(83);
    seen.slivers(9);
    assert!(seen.first > 0 && seen.later > 0, "{seen:?}");
}

#[test]
#[ignore = "the full sweep of the samples above; run in release"]
fn a_frame_keeps_its_guarantees_everywhere() {
    for full in [false, true] {
        let start = || {
            if full {
                Seen::full_cache()
            } else {
                Seen::default()
            }
        };
        let boards: Vec<u64> = (0..160).collect();
        on_every_core(&boards, |n| random(&mut start(), *n, 110));
        let sweeps: [fn(&mut Seen); 5] = [
            |seen| seen.fixtures(1),
            |seen| seen.stacks(1),
            |seen| seen.slivers(1),
            |seen| over_small_shapes(seen, 1),
            |seen| crowds(seen, 1),
        ];
        on_every_core(&sweeps, |sweep| sweep(&mut start()));
    }
}

fn detail_of(frame: &Checked, id: &str) -> Detail {
    frame.grants[frame.at(id).unwrap()].detail
}

/// The layout that costs the most shapes if the slot's item takes its memory before the shapes
/// beneath it have theirs. All 1,601 stay as they are, so the box keeps its outline.
#[test]
fn a_crowded_board_loses_no_shape_to_its_background() {
    let of = Scene::build(&cross_box(), &MEASURE);
    let view = at_notch(&of, CANVAS, 2.0, 5);
    let board = crowd(view, 150, SOLID, 100, 1500);
    let frame = Seen::default().check("crowd", &Scene::build(&board, &MEASURE), &board, view);
    assert_eq!((frame.grants.len(), frame.slot), (1601, None));
    let dots = frame.grants.iter().filter(|g| g.detail == Detail::Dot);
    assert_eq!(dots.count(), 0);
    assert_eq!(detail_of(&frame, "c"), Detail::Simple);
}

#[test]
fn the_box_is_hatched_while_everything_fits_the_memory_and_outlined_past_it() {
    let of = Scene::build(&cross_box(), &MEASURE);
    let view = at_notch(&of, CANVAS, 1.0, 0);
    for (count, want) in [(144, Detail::Full), (145, Detail::Simple)] {
        let below = (0..count).map(|i| {
            let at = [0.618_034, 0.754_877].map(|step| (f64::from(i) * step).fract() * 3650.0);
            let at = (at[0] as i32 - 1900, at[1] as i32 - 1900);
            boxed(&format!("a{i:03}"), at, (150, 150), HACHURE, 10)
        });
        let board = with(
            with(cross_box(), below),
            [boxed("t", (-100, -100), (200, 200), None, 10)],
        );
        let frame = Seen::default().check("memory", &Scene::build(&board, &MEASURE), &board, view);
        assert_eq!(detail_of(&frame, "c"), want, "over {count} shapes");
        let small = frame.grants.iter().filter(|g| g.detail == Detail::Full);
        assert_eq!(
            small.count(),
            count as usize + 1 + usize::from(want == Detail::Full)
        );
    }
}

/// The box's own cut nearly fills the pool here, so the slot pays it and the pool keeps enough.
#[test]
fn a_first_cut_that_nearly_fills_the_pool_leaves_the_outlines_beneath_it() {
    let board = with(cross_box(), six((0, 0)));
    let scene = Scene::build(&board, &MEASURE);
    let of = Scene::build(&cross_box(), &MEASURE);
    let mut seen = Seen::default();
    let frame = seen.check("notch 42", &scene, &board, at_notch(&of, CANVAS, 2.0, 42));
    assert_eq!((frame.slot, seen.reserve), (Some((0, true)), 1));
    assert!(
        frame.grants.iter().all(|g| g.detail == Detail::Full),
        "{:?}",
        frame.grants
    );
}

/// Painted whole and off the edge, the box fits the pool and leaves it almost nothing: the shapes
/// beneath may be dots, as they are without a slot.
#[test]
fn a_box_the_pool_pays_whole_leaves_what_it_would_without_a_slot() {
    let of = Scene::build(&cross_box(), &MEASURE);
    let zoom = at_notch(&of, CANVAS, 1.0, 0).camera.zoom * 1.01_f64.powi(30);
    let view = centred(
        CANVAS,
        1.0,
        zoom,
        (2000.0 + 0.7 * CANVAS.0 / 2.0 / zoom + 0.37, 2000.61),
    );
    let side = (200.0 / zoom) as i32;
    let below = (0..6).map(|i| {
        let at = (1500 - side / 2 + i, 1190 - side / 3 + i);
        boxed(&format!("a{i}"), at, (side, side * 2 / 3), None, 10)
    });
    let board = with(cross_box(), below);
    let frame = Seen::default().check(
        "nearly spent",
        &Scene::build(&board, &MEASURE),
        &board,
        view,
    );
    assert_eq!((detail_of(&frame, "c"), frame.slot), (Detail::Full, None));
    let left = frame.no_slot.pass[0].left.shade;
    assert!(left < 100_000, "zoom {zoom}: {left} left");
    // `check` holds every item to the frame without a slot.
    assert!(frame.grants.iter().any(|g| g.detail == Detail::Dot));
}

/// Zoomed in past the box's edges its rough outline costs nothing and its simple one far more
/// than a spent pool holds. The slot still hatches it, and the pool is not charged.
#[test]
fn a_box_whose_outline_the_pool_cannot_hold_is_hatched_from_the_slot() {
    let of = Scene::build(&cross_box(), &MEASURE);
    let view = at_notch(&of, CANVAS, 2.0, 40);
    let top = (0..9).map(|i| boxed(&format!("t{i}"), (-60 + 3 * i, -40), (120, 80), HACHURE, 10));
    let board = with(cross_box(), top);
    let frame = Seen::default().check("spent", &Scene::build(&board, &MEASURE), &board, view);
    let at = frame.at("c").unwrap();
    let (was, asked) = (&frame.no_slot.pass[at], &frame.items[at]);
    let left = frame.no_slot.pass[at - 1].left.shade;
    assert!(
        asked.rest.1 <= left && left < asked.simple.1,
        "{asked:?}, {left} left"
    );
    assert_eq!((was.looked, was.detail), (true, Detail::Dot));
    assert_eq!(
        (frame.slot, frame.grants[at].detail),
        (Some((at, false)), Detail::Full)
    );
}

/// The top left corner of `cross_box` mid canvas: far enough in, its outline alone charges more
/// than the pool.
fn corner(scale: f64, zoom: f64) -> View {
    centred(CANVAS, scale, zoom, (-2000.0, -2000.0))
}

/// A small outline over that corner: it takes the first item's allowance.
fn mark() -> BoardItem {
    boxed("t", (-2004, -2004), (8, 8), None, 10)
}

/// Checks `board` in `view` and returns the frame.
fn checked(name: &str, board: &Board, view: View) -> Checked {
    Seen::default().check(name, &Scene::build(board, &MEASURE), board, view)
}

#[test]
fn a_box_at_its_rim_keeps_its_outline_when_the_slot_is_taken() {
    let view = corner(2.0, 3.0);
    // By the first item, a box like it.
    let twin = boxed("d", (-2000, -2000), (4000, 4000), CROSS, 10);
    let frame = checked("twins", &with(cross_box(), [twin]), view);
    assert_eq!((frame.slot, frame.want.late), (Some((0, true)), None));
    assert_eq!(detail_of(&frame, "c"), Detail::Simple);
    // By a box beneath it, whose fill the pass looked at and refused.
    let low = boxed("b", (-4000, -4000), (4000, 4000), CROSS, 10);
    let board = with(cross_box(), [mark(), low]);
    let frame = checked("a lower one", &board, view);
    let at = frame.at("b").unwrap();
    assert_eq!((frame.slot, frame.want.late), (Some((at, false)), None));
    assert_eq!(detail_of(&frame, "c"), Detail::Simple);
}

#[test]
fn a_box_at_its_rim_keeps_its_outline_past_the_look_limit() {
    let view = corner(2.0, 8.0);
    for (count, want) in [(12, Detail::Full), (13, Detail::Simple)] {
        // The corner of each shows a unit or so at the far end of the canvas.
        let place = |i| boxed(&format!("t{i:02}"), (-1921, -1953), (4000, 4000), CROSS, 10);
        let frame = checked("limit", &with(cross_box(), (0..count).map(place)), view);
        let left = frame.want.pass.last().unwrap().left;
        assert!(left.slot, "under {count}");
        assert_eq!(left.looked >= FILL_SUBPATHS_MAX, want == Detail::Simple);
        assert_eq!(detail_of(&frame, "c"), want, "under {count}");
    }
}

/// `count` dotted outlines beneath the box: much memory for little shade.
fn dotted(count: usize) -> impl Iterator<Item = BoardItem> {
    (0..count).map(|i| {
        let mut e = boxed(&format!("a{i:03}"), (-1990, -1990), (40, 40), None, 5);
        e.stroke.dash = Dash::Dotted;
        e
    })
}

/// The most of `dotted` beneath the box that leave its cut the memory it needs.
const ROOM: usize = 257;

#[test]
fn a_box_at_its_rim_keeps_its_outline_when_memory_is_short() {
    let view = corner(2.0, 3.0);
    for (count, want) in [(ROOM, Detail::Full), (ROOM + 1, Detail::Simple)] {
        let board = with(with(cross_box(), dotted(count)), [mark()]);
        let frame = checked("memory", &board, view);
        assert_eq!(frame.want.late, frame.at("c"), "looked at over {count}");
        assert_eq!(detail_of(&frame, "c"), want, "over {count}");
        let full = frame.grants.iter().filter(|g| g.detail == Detail::Full);
        let hatched = usize::from(want == Detail::Full);
        assert_eq!(full.count(), count + 1 + hatched);
    }
}

/// The upper of two boxes needs more memory than is left. The lower would fit, and is not tried.
#[test]
fn no_second_box_is_looked_at_when_the_first_cannot_be_paid_for() {
    let view = corner(2.0, 3.0);
    let upper = boxed("d", (-2000, -2000), (4000, 4000), CROSS, 10);
    let lower = background(FillStyle::Hachure, Dash::Solid, 10);
    let lower = with(with(lower, dotted(ROOM + 1)), [mark()]);
    let frame = checked("the lower alone", &lower, view);
    assert_eq!(detail_of(&frame, "c"), Detail::Full);
    let frame = checked("both", &with(lower, [upper]), view);
    assert_eq!((frame.slot, frame.want.late), (None, frame.at("d")));
    for id in ["c", "d"] {
        assert_eq!(detail_of(&frame, id), Detail::Simple, "{id}");
    }
}

/// The pass refuses the upper box's cut, and the dotted shapes leave no memory to raise it. That
/// ended cutting, so the lower box's cut is not priced either, though it would fit.
#[test]
fn no_box_is_cut_late_once_the_pass_has_refused_a_cut() {
    let view = corner(2.0, 3.0);
    // No edge of the upper box shows, so the pass looks at its fill.
    let upper = boxed("d", (-4000, -4000), (4000, 4000), CROSS, 10);
    let above = dotted(ROOM + 1).enumerate().map(|(i, mut e)| {
        e.id = placemat_core::board::ElementId::new(&format!("s{i:03}")).unwrap();
        e
    });
    let lower = background(FillStyle::Hachure, Dash::Solid, 10);
    let lower = with(with(lower, above), [mark()]);
    let frame = checked("the lower alone", &lower, view);
    assert_eq!(detail_of(&frame, "c"), Detail::Full);
    let frame = checked("both", &with(lower, [upper]), view);
    let at = frame.at("c").unwrap();
    assert_eq!((frame.slot, frame.want.late), (None, Some(at)));
    assert!(!frame.want.pass[at].left.cutting);
    // What it holds counts too, so its cut is within the memory and the slot.
    let (cut, held) = (frame.items[at].cut.unwrap(), frame.want.steps[at].paid.0);
    assert!(cut.0 <= frame.want.end.bytes + held && cut.1 <= SHADE_SOLO_MAX);
    assert_ne!(detail_of(&frame, "c"), Detail::Full);
}

/// Whether hatching `item` whole charges more than is cheap, and still no more than the slot.
fn is_dear(item: &Asked) -> bool {
    item.whole.1 > SHADE_WHOLE_MAX && item.whole.1 <= SHADE_SOLO_MAX
}

/// On a 5K display a box inside the canvas can charge that much. There is nothing to cut off it,
/// so the slot pays it whole.
#[test]
fn a_late_look_hatches_a_dear_box_inside_the_canvas_whole() {
    let mut e = boxed("c", (-750, -750), (1500, 1500), CROSS, 5);
    e.stroke.dash = Dash::Dotted;
    let board = with(Board::new(), [e]);
    let view = at_notch(&Scene::build(&board, &MEASURE), (2560.0, 1406.0), 2.0, 0);
    // Four dotted frames about it leave the pool less than its outline.
    let frames = (0..4).map(|i| {
        let mut e = boxed(&format!("t{i}"), (-750, -750), (1500, 1500), None, 5);
        e.stroke.dash = Dash::Dotted;
        e
    });
    let frame = checked("inside", &with(board, frames), view);
    let at = frame.at("c").unwrap();
    let item = &frame.items[at];
    assert!(is_dear(item) && item.cut.is_none(), "{item:?}");
    assert_eq!((frame.slot, frame.want.late), (Some((at, false)), Some(at)));
    assert_eq!(detail_of(&frame, "c"), Detail::Full);
}

/// Reaching off the canvas, an item that charges that much is cut although the slot could pay it
/// whole.
#[test]
fn a_late_look_cuts_what_the_slot_could_pay_whole() {
    let mut e = boxed("c", (-4000, -4000), (8000, 8000), HACHURE, 40);
    e.stroke.dash = Dash::Dotted;
    let board = with(Board::new(), [shaped(e, SHAPES[1])]);
    let view = at_notch(&Scene::build(&board, &MEASURE), CANVAS, 2.0, 10);
    let small = boxed("t", (-4, -4), (8, 8), None, 10);
    let frame = checked("reaching off", &with(board, [small]), view);
    let at = frame.at("c").unwrap();
    assert!(is_dear(&frame.items[at]), "{:?}", frame.items[at]);
    assert_eq!((frame.slot, frame.want.late), (Some((at, false)), Some(at)));
    assert!(frame.want.steps[at].cut);
}

#[test]
fn a_dashed_box_is_hatched_at_its_rim_while_its_outline_fits_the_slot() {
    let board = with(
        background(FillStyle::CrossHatch, Dash::Dashed, 10),
        [mark()],
    );
    for (scale, want) in [(1.0, Detail::Full), (2.0, Detail::Dot)] {
        let frame = checked("dashed", &board, corner(scale, 3.0));
        let at = frame.at("c").unwrap();
        let fits = frame.items[at].rest.1 <= SHADE_SOLO_MAX;
        assert_eq!(fits, want == Detail::Full);
        assert_eq!(frame.want.late, fits.then_some(at));
        assert_eq!(frame.no_slot.steps[at].detail, Detail::Dot);
        assert_eq!(frame.grants[at].detail, want, "x{scale}");
    }
}

#[test]
fn an_ellipse_whose_outline_is_past_the_slot_stays_as_it_was() {
    for (half, zoom, want) in [(2000, 2.0, Detail::Full), (10_000, 3.0, Detail::Dot)] {
        let round = boxed("c", (-half, -half), (2 * half, 2 * half), CROSS, 10);
        // Where the outline runs at 45 degrees.
        let at = -f64::from(half) * std::f64::consts::FRAC_1_SQRT_2;
        let on = at as i32 - 4;
        let small = boxed("t", (on, on), (8, 8), None, 10);
        let board = with(Board::new(), [shaped(round, SHAPES[1]), small]);
        let frame = checked("ellipse", &board, centred(CANVAS, 2.0, zoom, (at, at)));
        let at = frame.at("c").unwrap();
        let past = frame.items[at].rest.1 > SHADE_SOLO_MAX;
        assert_eq!(past, want == Detail::Dot, "{:?}", frame.items[at]);
        assert_eq!(frame.want.late, (!past).then_some(at));
        assert_eq!(frame.grants[at].detail, want);
        assert_ne!(frame.no_slot.steps[at].detail, Detail::Full);
    }
}

/// A fill that will not build costs its look and leaves the outline, and no later frame tries it.
#[test]
fn a_late_look_at_a_fill_that_fails_leaves_the_outline() {
    let board = with(cross_box(), [mark()]);
    let scene = Scene::outline(&board, &MEASURE);
    let (mut prices, mut fills) = (PriceCache::default(), FillStore::default());
    for v in scene.visible(scene.bounds().unwrap()) {
        v.fill.iter().for_each(|key| fills.doom(*key));
    }
    for tried in [true, false] {
        let mut cuts = CutStore::default();
        let planned = super::super::plan(
            &scene,
            &board,
            corner(2.0, 8.0),
            None,
            &BTreeSet::new(),
            &mut Previews::default(),
            &mut prices,
            &mut fills,
            &mut cuts,
        );
        let p = &planned[0];
        assert_eq!((p.item.id.as_str(), p.grant.detail), ("c", Detail::Simple));
        assert!(p.raised.is_none() && cuts.made() == 0);
        let looked = p.late.map(|left| (left.looked, left.slot));
        assert_eq!(looked, tried.then_some((FAILED_SUBPATHS, true)));
    }
}

/// A raised box paints its cut as it does with nothing on top, whether the scene holds its fill or
/// the planner built it, and whether the pass looked at it or skipped it at its rim.
#[test]
fn a_raised_box_paints_the_curves_it_paints_alone() {
    let (alone, top) = (cross_box(), boxed("t", (-100, -100), (200, 200), None, 10));
    let rim = boxed("t2", (-2004, -2004), (8, 8), None, 10);
    let under = with(alone.clone(), [top, rim]);
    let of = Scene::build(&alone, &MEASURE);
    let paint = |scene: &Scene, board: &Board, view: View| {
        let (mut prices, mut cuts) = (PriceCache::default(), CutStore::default());
        let (mut fills, hidden) = (FillStore::default(), BTreeSet::new());
        let planned = super::super::plan(
            scene,
            board,
            view,
            None,
            &hidden,
            &mut Previews::default(),
            &mut prices,
            &mut fills,
            &mut cuts,
        );
        let p = planned.iter().find(|p| p.item.id.as_str() == "c").unwrap();
        assert_eq!(p.grant.detail, Detail::Full);
        let mut held = OutlineCache::default();
        let curves = painted(p, board, view, &prices, &mut held, &mut cuts);
        (p.raised.is_some(), p.route, curves)
    };
    let notch = |n| at_notch(&of, CANVAS, 2.0, n);
    for (at, view, route) in [
        ("fit", notch(0), Route::Whole),
        ("notch 15", notch(15), Route::Cut),
        ("the corner", corner(2.0, 8.0), Route::Cut),
    ] {
        let (raised, on, want) = paint(&of, &alone, view);
        assert_eq!((raised, on), (false, route));
        for scene in [
            Scene::build(&under, &MEASURE),
            Scene::outline(&under, &MEASURE),
        ] {
            let (raised, on, got) = paint(&scene, &under, view);
            assert_eq!((raised, on), (true, route), "{at}");
            assert!(got == want, "{at}: other curves");
        }
    }
}

/// The 4000 box with a dashed outline under `count` hachured squares `side` wide, seen at `zoom` in
/// a large window half a canvas below the box's middle. The squares leave the pool less than the
/// box's outline charges there, so its fill is looked at only after the pass.
fn dashed_under(count: i32, side: i32, zoom: f64) -> (Board, View) {
    let board = background(FillStyle::CrossHatch, Dash::Dashed, 10);
    under_squares(board, count, side, zoom)
}

/// `board` under `count` hachured squares `side` wide and the view of `dashed_under`.
fn under_squares(board: Board, count: i32, side: i32, zoom: f64) -> (Board, View) {
    let canvas = (2560.0, 1406.0);
    let below = 0.5 * canvas.1 / zoom;
    let square = |i: i32| {
        let at = (7 * i - side / 2, below as i32 - side / 2 + 5 * i);
        boxed(&format!("t{i:02}"), at, (side, side), HACHURE, 20)
    };
    let view = centred(canvas, 1.5, zoom, (0.0, below));
    (with(board, (0..count).map(square)), view)
}

/// A view in which the late look hatches the box, and only on its cut's closer price.
pub(super) fn late_on_the_closer_price() -> (Board, View) {
    dashed_under(6, 1200, 0.5944)
}

/// The slot can pay this box whole, though not its cut on the first price. It paints whole at that
/// price, as it always did, though the cut's closer price is lower and would fit too.
#[test]
fn a_late_look_tries_the_closer_price_only_after_the_whole_fill() {
    let (board, view) = dashed_under(1, 1700, 0.5594);
    let scene = Scene::build(&board, &MEASURE);
    let (planned, ..) = super::hatch_cut::fresh_plan(&scene, &board, view);
    let frame = checked("whole", &board, view);
    let at = frame.at("c").unwrap();
    let (item, p) = (&frame.items[at], &planned[0]);
    let (cut, closer) = (item.cut.unwrap(), item.closer.unwrap());
    assert!(is_dear(item) && cut.1 > SHADE_SOLO_MAX, "{item:?}");
    assert!(
        closer.1 < item.whole.1 && closer.1 <= SHADE_SLOT_CUT_MAX,
        "{item:?}"
    );
    assert!(p.late.is_some(), "looked at after the pass");
    assert_eq!((p.item.id.as_str(), p.route), ("c", Route::Whole));
    assert_eq!(p.grant.detail, Detail::Full);
    assert_eq!((p.cost.full, p.cost.full_shade), item.whole);
    assert_eq!(
        (frame.old.slot, frame.old.end),
        (frame.want.slot, frame.want.end)
    );
}

#[test]
fn a_late_look_hatches_a_box_on_its_cuts_closer_price() {
    let (board, view) = late_on_the_closer_price();
    let frame = checked("closer", &board, view);
    let at = frame.at("c").unwrap();
    assert_eq!((frame.old.late, frame.old.slot), (Some(at), None));
    assert_eq!((frame.want.late, frame.want.closer), (Some(at), Some(at)));
    assert!(!frame.want.end.cutting, "its cut was refused before that");
    assert_eq!(detail_of(&frame, "c"), Detail::Full);
}

/// Of two large boxes the lower has the slot where the first price refuses the upper one's cut. It
/// keeps it, though the closer price could pay for the upper one.
#[test]
fn the_lower_of_two_large_boxes_keeps_the_slot_it_has() {
    let low = boxed("b", (-750, -750), (1500, 1500), CROSS, 10);
    let board = with(cross_box(), [low]);
    let scene = Scene::build(&board, &MEASURE);
    let mut seen = Seen::default();
    for view in lost_views() {
        let frame = seen.check("two", &scene, &board, view);
        if frame.old.slot == Some((1, false)) {
            assert_eq!((frame.want.slot, frame.want.closer), (frame.old.slot, None));
            let details = ["c", "b"].map(|id| detail_of(&frame, id));
            assert_eq!(details, [Detail::Simple, Detail::Full]);
        }
    }
    assert!(seen.gave_way > 5, "{seen:?}");
}

/// Squares over a dashed hachured box over a solid cross-hatched one, whose refused cut must not
/// take the slot that hatches the upper box.
#[test]
fn board_taken_from_above() {
    let canvas = (2560.0, 1406.0);
    let mut late = 0;
    for count in 1..=8 {
        for side in [600, 900, 1200, 1700] {
            for step in 0..12 {
                let zoom = 0.54 * 1.03_f64.powi(step);
                let below = 0.5 * canvas.1 / zoom;
                let square = |i: i32| {
                    let at = (7 * i - side / 2, below as i32 - side / 2 + 5 * i);
                    boxed(&format!("t{i:02}"), at, (side, side), HACHURE, 20)
                };
                let upper = background(FillStyle::Hachure, Dash::Dashed, 10);
                let lower = boxed("b", (-2000, -2000), (4000, 4000), CROSS, 10);
                let board = with(with(upper, [lower]), (0..count).map(square));
                let view = centred(canvas, 1.5, zoom, (0.0, below));
                let frame = checked(&format!("{count} of {side} at {zoom}"), &board, view);
                late += usize::from(frame.old.late.is_some() && frame.old.slot.is_some());
            }
        }
    }
    assert!(
        late > 0,
        "no view had the upper box raised late: change the sweep"
    );
}

/// A 4000 box about the origin with a dashed outline.
fn dashed(id: &str, style: Option<FillStyle>) -> BoardItem {
    let mut e = boxed(id, (-2000, -2000), (4000, 4000), style, 10);
    e.stroke.dash = Dash::Dashed;
    e
}

/// The late look finds a box beneath the one whose cut was refused, and that box keeps the slot.
#[test]
fn a_late_item_beneath_a_refused_cut_keeps_the_slot() {
    let boxes = with(cross_box(), [dashed("b", HACHURE)]);
    let mut seen = Seen::default();
    for (count, side, zoom) in [(1, 1700, 0.6078), (6, 1200, 0.5562), (8, 900, 0.5901)] {
        let (board, view) = under_squares(boxes.clone(), count, side, zoom);
        let scene = Scene::build(&board, &MEASURE);
        let frame = seen.check(&format!("{count} of {side}"), &scene, &board, view);
        let (upper, lower) = (frame.at("c"), frame.at("b"));
        assert_eq!((frame.old.refused, frame.old.late), (upper, lower));
        assert_eq!(frame.want.slot, lower.map(|at| (at, false)));
        assert_eq!(detail_of(&frame, "b"), Detail::Full);
    }
    assert_eq!((seen.late, seen.gave_way), (3, 3), "{seen:?}");
}

/// A box whose cut is refused, under one that the late look finds and the slot cannot pay for.
pub(super) fn under_a_failed_late_look() -> (Board, View) {
    let boxes = with(
        Board::new(),
        [
            dashed("c", CROSS),
            boxed("b", (-2000, -2000), (4000, 4000), CROSS, 10),
        ],
    );
    under_squares(boxes, 6, 1200, 0.5562)
}

#[test]
fn a_refused_cut_is_hatched_after_a_late_look_that_fails() {
    let (board, view) = under_a_failed_late_look();
    let frame = checked("failed look", &board, view);
    let (upper, lower) = (frame.at("c"), frame.at("b"));
    assert_eq!((frame.old.late, frame.old.slot), (upper, None));
    assert_eq!((frame.want.late, frame.want.closer), (upper, lower));
    assert_eq!(detail_of(&frame, "b"), Detail::Full);
    assert_ne!(detail_of(&frame, "c"), Detail::Full);
}

/// Boxes too large to paint whole, whose corners just show, use up the looks of the frame down to the
/// large box, so there is no late look at all.
#[test]
fn a_refused_cut_is_hatched_past_the_look_limit() {
    let view = centred((1920.0, 1046.0), 2.0, 0.4914, (0.0, 0.0));
    let place = |i| {
        boxed(
            &format!("t{i:02}"),
            (1950, 1061),
            (34_000, 34_000),
            CROSS,
            10,
        )
    };
    let frame = checked("limit", &with(cross_box(), (0..6).map(place)), view);
    assert!(frame.want.end.looked >= FILL_SUBPATHS_MAX);
    assert_eq!((frame.want.late, frame.want.closer), (None, frame.at("c")));
    assert_eq!(detail_of(&frame, "c"), Detail::Full);
}

/// Every `every`th view of large boxes over, under and among others, in large windows about the
/// zooms at which the first price refuses a cut.
fn large_windows(seen: &mut Seen, every: usize) {
    let box_of =
        |id: &str, side: i32, style| boxed(id, (-side / 2, -side / 2), (side, side), style, 10);
    let boards = [
        ("over six", with(cross_box(), six((0, 300)))),
        ("over a box", with(cross_box(), [box_of("b", 1500, CROSS)])),
        (
            "over a large box",
            with(cross_box(), [box_of("b", 4000, HACHURE)]),
        ),
        (
            "under a small box",
            with(cross_box(), [box_of("t", 200, None)]),
        ),
        (
            "8000 over a box",
            with(
                Board::new(),
                [box_of("c", 8000, CROSS), box_of("b", 1000, HACHURE)],
            ),
        ),
        ("late", late_on_the_closer_price().0),
        ("late and whole", dashed_under(1, 1700, 0.5594).0),
    ];
    let mut n = 0;
    for (name, board) in &boards {
        let scene = Scene::build(board, &MEASURE);
        for (canvas, scale) in LARGE {
            for step in 0..24 {
                let zoom = canvas.0 / 4000.0 * 0.5 * 1.06_f64.powi(step);
                for (x, y) in [(0.0, 0.0), (0.25, 0.25), (0.0, 0.5), (0.5, 0.0)] {
                    n += 1;
                    if n % every == 0 {
                        let centre = (x * canvas.0 / zoom, y * canvas.1 / zoom);
                        let view = centred(canvas, scale, zoom, centre);
                        seen.check(&format!("{name}, zoom {zoom}"), &scene, board, view);
                    }
                }
            }
        }
    }
}

#[test]
fn a_frame_keeps_its_guarantees_in_large_windows() {
    let mut seen = Seen::default();
    large_windows(&mut seen, 13);
    assert!(seen.closer > 0 && seen.gave_way > 0, "{seen:?}");
}

/// The timed comparison of the closer price against none switches it off, so "off" has to be the
/// frame as it was, item by item.
#[test]
fn a_frame_with_the_closer_price_switched_off_is_as_it_was() {
    let mut seen = Seen::switched_off();
    large_windows(&mut seen, 13);
    assert!(seen.turned_off > 10 && seen.closer == 0, "{seen:?}");
}

#[test]
#[ignore = "the full sweep of the sample above; run in release"]
fn a_frame_keeps_its_guarantees_in_large_windows_everywhere() {
    for mut seen in [Seen::default(), Seen::full_cache()] {
        large_windows(&mut seen, 1);
        println!("PERF {seen:?}");
    }
}
