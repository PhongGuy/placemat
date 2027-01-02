//! The board canvas: one element that culls the scene once per frame, paints the visible
//! elements hand-drawn and publishes an accessibility leaf for each of them.

use std::cell::OnceCell;
use std::collections::BTreeSet;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use gpui_kit::accesskit::{self, Role};
use gpui_kit::component::{ActiveTheme as _, ThemeMode};
use gpui_kit::{
    A11ySubtreeBuilder, App, BorderStyle, Bounds, ContentMask, CursorStyle, DecorationRun,
    DispatchPhase, Element, ElementId, Entity, GlobalElementId, Hitbox, HitboxBehavior, Hsla,
    InspectorElementId, LayoutId, LineLayout, MouseMoveEvent, MouseUpEvent, Path, Pixels, Point,
    Rgba, Style, TextAlign, TextRun, UnderlineStyle, Window, fill, font, outline, point, px,
    relative, size, underline_y_offset,
};
#[cfg(test)]
use gpui_kit::{LineCap, LineJoin, PathBuilder, PathStyle, StrokeOptions};
use placemat_core::board::{Align, Appearance, Board, Element as BoardItem, Fill, Stroke};
use placemat_core::edit::{OUTLINE_GAP_PX, Selection};
use placemat_core::scene::{
    Camera, Detail, Draft, Geometry, Label, LabelLine, Op, OpSet, Paint, Rect, Scene, SetKind,
    Visible, dash_array, fill_of, label_px, round_caps, set_colour, set_paint, sketch_px,
    stroke_px,
};
use placemat_core::text::is_blank;

use crate::console;
#[cfg(test)]
use crate::viewer::budget::Left;
use crate::viewer::budget::{
    CULL_PX, Cost, Grant, PathCost, Pools, SHADE_CUT_MAX, SHADE_WHOLE_MAX, SlotUse, label_cost,
    stroke_curves, stroke_l1, whole,
};
use crate::viewer::cut::{Cut, Pen};
use crate::viewer::cuts::CutStore;
use crate::viewer::editor::{BoardEditor, ViewState};
use crate::viewer::fills::{FAILED_SUBPATHS, FillStore};
use crate::viewer::frame::{self, Item, Leaf};
use crate::viewer::glyphs;
use crate::viewer::handles::{self, Focus};
use crate::viewer::measure::{Faces, LINE_HEIGHT_EM};
#[cfg(test)]
use crate::viewer::outline::stroke_at;
use crate::viewer::outline::{Measured, Outline, Placing, Seg, Sink, set_measured, stroke_part};
use crate::viewer::outline_cache::{OutlineCache, Parts, Slot};
use crate::viewer::paint;
use crate::viewer::prices::{Culled, Culls, Entry, Key, List, PriceCache, Record, crosses, within};
use crate::viewer::text_edit::Hidden;

/// The side of the square a `Dot`-detail element paints, in logical pixels.
const DOT_PX: f32 = 2.0;

/// The selection outline's border width, in logical pixels.
const OUTLINE_BORDER_PX: f64 = 2.0;
/// The marquee's fill opacity over the selection colour.
const MARQUEE_ALPHA: f32 = 0.1;
/// The bind hint's border width, in logical pixels.
const HINT_BORDER_PX: f32 = 2.0;
/// The bind hint's wash opacity over the selection colour.
const HINT_ALPHA: f32 = 0.15;

/// The canvas that paints an editor's board through the shared camera.
#[non_exhaustive]
pub struct BoardElement {
    editor: Entity<BoardEditor>,
    view: Rc<ViewState>,
    draft: Option<(BoardItem, Arc<Draft>)>,
    followers: Vec<(placemat_core::board::ElementId, Draft)>,
    editing: Option<Hidden>,
}

impl BoardElement {
    /// A canvas over `editor`'s document, reading and fitting the camera in `view`.
    pub(crate) fn new(editor: Entity<BoardEditor>, view: Rc<ViewState>) -> Self {
        Self {
            editor,
            view,
            draft: None,
            followers: Vec::new(),
            editing: None,
        }
    }

    /// Paints `draft` (the element and its geometry) above every board element.
    pub(crate) fn with_draft(self, draft: Option<(BoardItem, Arc<Draft>)>) -> Self {
        Self { draft, ..self }
    }

    /// Paints `followers` (arrows drafted where a gesture leaves them) in place of their
    /// board versions, under the shape being drawn.
    pub(crate) fn with_followers(
        self,
        followers: Vec<(placemat_core::board::ElementId, Draft)>,
    ) -> Self {
        Self { followers, ..self }
    }

    /// Leaves out what an open text editor covers, so only the overlay shows that text.
    pub(crate) fn with_editing(self, editing: Option<Hidden>) -> Self {
        Self { editing, ..self }
    }
}

/// One thing to paint, in the board's paint order.
enum Draw {
    Path(Path, Rgba),
    Dot(Bounds<Pixels>, Rgba),
    Text(Box<TextLine>),
}

/// One label line laid out at its exact size from glyphs shaped at its raster size, the
/// colours and tag backgrounds it paints with, and where it starts once aligned. `marks` are
/// the spans `(x, width)` from the origin that `mark` underlines: the words mixing lookalike
/// scripts.
struct TextLine {
    layout: LineLayout,
    decorations: Vec<DecorationRun>,
    origin: Point<Pixels>,
    line_height: Pixels,
    marks: Vec<(Pixels, Pixels)>,
    mark: UnderlineStyle,
}

/// What one prepaint built: the accessibility leaves and everything to paint. It holds only
/// owned data, because the a11y pass that reads the leaves gets no app to read the editor with.
#[non_exhaustive]
pub struct Frame {
    leaves: Vec<Leaf>,
    draws: Vec<Draw>,
    /// Each selected item's outline, in window pixels.
    outlines: Vec<Bounds<Pixels>>,
    /// The marquee being dragged, in window pixels.
    marquee: Option<Bounds<Pixels>>,
    /// The handle target's resize handle squares, in window pixels.
    squares: Vec<Bounds<Pixels>>,
    /// The box around the shape an arrow end would bind to, in window pixels.
    hint: Option<Bounds<Pixels>>,
    /// The colour outlines, handle borders, the marquee and the bind hint paint in.
    accent: Hsla,
    /// The theme colour handle squares fill with.
    handle_fill: Hsla,
    /// The canvas hitbox the hovered handle's cursor is set on.
    hitbox: Hitbox,
    /// The cursor for the hovered handle, if any.
    cursor: Option<CursorStyle>,
    /// Whether a resize runs, so its cursor holds past the canvas edge.
    resizing: bool,
}

impl Element for BoardElement {
    type RequestLayoutState = ();
    type PrepaintState = Frame;

    fn id(&self) -> Option<ElementId> {
        Some("canvas".into())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = Style {
            size: size(relative(1.).into(), relative(1.).into()),
            ..Style::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Frame {
        // Until the user pans or zooms, the fit follows the canvas size, so a window that
        // settles at a new size after its first frame still shows the whole board.
        self.view.canvas.set(Some(bounds));
        let viewport = (
            f64::from(f32::from(bounds.size.width)),
            f64::from(f32::from(bounds.size.height)),
        );
        let mut framing = self.view.framing.get();
        let editor = self.editor.read(cx);
        let (doc, tool) = (editor.document(), editor.tools());
        let camera = framing.camera_for(doc.scene().bounds(), viewport);
        self.view.framing.set(framing);
        let corner = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
        let board = doc.board();
        let scale = f64::from(window.scale_factor());
        let view = View {
            camera,
            viewport,
            scale,
            tags: TagColours {
                fg: cx.theme().muted_foreground,
                bg: cx.theme().muted,
            },
            appearance: appearance(cx.theme().mode),
            faces: cx.try_global::<Faces>().copied().unwrap_or_default(),
            moving: self.view.settle.get().is_moving(Instant::now()),
        };
        // The select tool refuses to start a drag on a read-only board, so no preview comes here.
        let drag = tool
            .preview()
            .map(|(dx, dy)| ((f64::from(dx), f64::from(dy)), doc.selection()));
        // A resized element and the arrows following a gesture paint as drafts, so their
        // board versions step aside.
        let hidden: BTreeSet<placemat_core::board::ElementId> = tool
            .resizing()
            .map(|e| e.id.clone())
            .into_iter()
            .chain(self.followers.iter().map(|(id, _)| id.clone()))
            .chain(match &self.editing {
                Some(Hidden::Element(id)) => Some(id.clone()),
                Some(Hidden::Label(_)) | None => None,
            })
            .collect();
        // An edited label steps aside while its shape still paints.
        let no_label = match &self.editing {
            Some(Hidden::Label(id)) => Some(id),
            Some(Hidden::Element(_)) | None => None,
        };
        let mut previews = Previews::of(doc.scene(), board, &self.followers, self.draft.as_ref());
        // The cuts are priced by the plan and painted by the builds, so one borrow spans both.
        let mut cuts = self.view.cuts.borrow_mut();
        // The other two are borrowed for the plan alone; the planned items borrow only the scene.
        let planned = {
            let mut prices = self.view.prices.borrow_mut();
            let mut fills = self.view.fills.borrow_mut();
            plan(
                doc.scene(),
                board,
                view,
                drag,
                &hidden,
                &mut previews,
                &mut prices,
                &mut fills,
                &mut cuts,
            )
        };
        let hit = planned.iter().any(|p| !whole(&p.cost, &p.grant));
        if hit != self.view.budget_hit.replace(hit) && cfg!(debug_assertions) {
            let state = if hit { "cuts" } else { "no longer cuts" };
            console::err(format_args!(
                "placemat: the frame budget {state} detail or labels"
            ));
        }
        let mut items = Vec::with_capacity(planned.len());
        let mut draws = Vec::new();
        // The outlines start their frame under the key `plan` just priced with.
        let mut held = self.view.outlines.borrow_mut();
        let key = Key::new(doc.scene().generation(), camera.zoom, scale);
        held.begin(key);
        // The plan's kept subpaths are read from the cache it left them on.
        let prices = self.view.prices.borrow();
        let culls = prices.culls();
        let mut above = Vec::new();
        for p in planned {
            if p.preview.is_some() {
                above.push(p);
                continue;
            }
            if let Some(e) = board.get(p.item.id) {
                let label = no_label != Some(&e.id);
                build(
                    &mut draws, &mut held, &mut cuts, &p, culls, e, label, view, corner, window,
                );
            }
            items.push(p.item);
        }
        // Previews go over the board and under the selection overlay: the arrows following a
        // gesture, then the shape being drawn. The plan gave them back in board order.
        above.sort_by_key(|p| p.v.rank);
        // Their ranks are their own, so the board's outlines would answer with another shape's.
        let mut drawn = OutlineCache::default();
        drawn.begin(key);
        for p in above {
            if let Some(e) = p.preview {
                let label = no_label != Some(&e.id);
                build(
                    &mut draws,
                    &mut drawn,
                    &mut previews.cuts,
                    &p,
                    culls,
                    e,
                    label,
                    view,
                    corner,
                    window,
                );
            }
        }
        drop(prices);
        drop(held);
        drop(cuts);
        // While a resize runs, its draft's bounds stand in for a line's or arrow's outline, and
        // while a move runs, the handles travel by the same offset the moved shapes paint at.
        let draft = tool
            .resizing()
            .and(self.draft.as_ref().map(|(_, d)| d.bounds));
        let offset = drag.map_or((0.0, 0.0), |(offset, _)| offset);
        let focus = tool
            .handle_target(doc)
            .map(|e| handles::focus(e, doc.board(), editor.measure(), draft, offset, camera));
        let (outlines, marquee) = overlay(
            &items,
            doc.selection(),
            focus.as_ref(),
            tool.marquee(),
            camera,
            corner,
        );
        // A read-only board never binds, so it never hints.
        let hint = tool
            .bind_hint()
            .filter(|_| !doc.is_read_only())
            .and_then(|id| hint_box(&items, &id))
            .map(|r| on_canvas(r, corner));
        let squares = focus
            .iter()
            .flat_map(|f| &f.squares)
            .map(|(_, r)| on_canvas(*r, corner))
            .collect();
        // Leaves are only read when GPUI builds the a11y tree; handle leaves follow the shapes'.
        let leaves = if window.is_a11y_active() {
            let mut leaves = frame::leaves(&items, board, doc.selection(), rect_of(bounds), scale);
            if let Some(f) = &focus {
                leaves.extend(frame::handle_leaves(f, rect_of(bounds), scale));
            }
            leaves
        } else {
            Vec::new()
        };
        let cursor = editor.hover().map(handles::cursor);
        let resizing = tool.resizing().is_some();
        Frame {
            leaves,
            draws,
            outlines,
            marquee,
            squares,
            hint,
            accent: selection_colour(appearance(cx.theme().mode)),
            handle_fill: cx.theme().background,
            hitbox: window.insert_hitbox(bounds, HitboxBehavior::Normal),
            cursor,
            resizing,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        frame: &mut Frame,
        window: &mut Window,
        cx: &mut App,
    ) {
        // A running gesture follows the pointer across the whole window, so a release over
        // the title bar or past the edge still ends it. Capture runs before any element
        // under the pointer can stop the event.
        let editor = self.editor.clone();
        window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture && !editor.read(cx).is_idle() {
                editor.update(cx, |ed, cx| ed.pointer_moved(e, cx));
            }
        });
        let editor = self.editor.clone();
        window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture && !editor.read(cx).is_idle() {
                editor.update(cx, |ed, cx| ed.release(e, cx));
            }
        });
        // The hovered handle's cursor shows over the canvas; a running resize keeps it
        // window-wide, latched to the pressed handle.
        match frame.cursor {
            Some(style) if frame.resizing => window.set_window_cursor_style(style),
            Some(style) => window.set_cursor_style(style, &frame.hitbox),
            None => {}
        }
        let draws = std::mem::take(&mut frame.draws);
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for draw in draws {
                match draw {
                    Draw::Path(path, colour) => window.paint_path(path, colour),
                    Draw::Dot(at, colour) => window.paint_quad(fill(at, colour)),
                    Draw::Text(text) => {
                        let TextLine {
                            layout,
                            decorations,
                            origin,
                            line_height,
                            marks,
                            mark,
                        } = *text;
                        // Tag backgrounds go down first, under the glyphs; a line that fails
                        // to paint leaves a gap and the frame goes on. The origin is already
                        // aligned, because gpui ends a band open at the line's end without
                        // the alignment offset.
                        let left = TextAlign::Left;
                        layout
                            .paint_background(
                                origin,
                                line_height,
                                left,
                                None,
                                &decorations,
                                window,
                                cx,
                            )
                            .ok();
                        layout
                            .paint(origin, line_height, left, None, &decorations, window, cx)
                            .ok();
                        // The waves go over the glyphs, placed from the glyphs themselves so
                        // a mixed-direction line is marked where its word is drawn.
                        let y = origin.y
                            + underline_y_offset(line_height, layout.ascent, layout.descent);
                        for (x, width) in marks {
                            window.paint_underline(point(origin.x + x, y), width, &mark);
                        }
                    }
                }
            }
            // Outlines, the bind hint, handle squares and the marquee sit over every element,
            // the marquee topmost.
            for at in &frame.outlines {
                let line = outline(*at, frame.accent, BorderStyle::Solid);
                window.paint_quad(line.border_widths(px(OUTLINE_BORDER_PX as f32)));
            }
            if let Some(at) = frame.hint {
                let hint = outline(at, frame.accent, BorderStyle::Solid)
                    .border_widths(px(HINT_BORDER_PX))
                    .background(frame.accent.opacity(HINT_ALPHA));
                window.paint_quad(hint);
            }
            for at in &frame.squares {
                let square = outline(*at, frame.accent, BorderStyle::Solid);
                window.paint_quad(square.background(frame.handle_fill));
            }
            if let Some(at) = frame.marquee {
                let wash = frame.accent.opacity(MARQUEE_ALPHA);
                window.paint_quad(outline(at, frame.accent, BorderStyle::Solid).background(wash));
            }
        });
    }

    fn a11y_role(&self) -> Option<Role> {
        Some(Role::Canvas)
    }

    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        frame::canvas_info(node);
    }

    fn a11y_synthetic_children(&mut self, frame: &mut Frame, builder: &mut A11ySubtreeBuilder) {
        for leaf in &frame.leaves {
            let mut node = accesskit::Node::new(leaf.role);
            node.set_author_id(leaf.author.clone());
            node.set_label(leaf.name.clone());
            if let Some(d) = &leaf.description {
                node.set_description(d.clone());
            }
            node.set_bounds(leaf.bounds);
            node.set_selected(leaf.selected);
            let id = builder.synthetic_node_id(&leaf.author);
            builder.push_child(id, node);
        }
    }
}

/// Whether the frame looked at an item's fill lines.
#[derive(Clone, Copy, Debug, PartialEq)]
enum FillLook {
    /// None to look at, or the item is too small to paint them. Its costs are exact.
    Absent,
    /// Priced, and counted against the limit. Its costs are exact.
    Looked { subpaths: u64 },
    /// Not looked at: Full costs at least this, the rough sets without the fill.
    Skipped { at_least: PathCost },
}

/// How an item's fill lines paint at Full detail.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Route {
    /// As the scene holds them, less the subpaths culled.
    Whole,
    /// Cut to the canvas, from the frame's `CutStore`.
    Cut,
}

/// What pays for an item's shade on the route picked for it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Source {
    /// The shade pool, or the slot if the item turns out to charge more than the pool holds.
    Pool,
    /// The slot, so that a cut the pool could pay leaves it a reserve.
    Slot,
}

/// The prices of the sets one item could paint this frame.
#[derive(Debug, PartialEq)]
struct ItemPrices {
    /// The fill lines looked at that the scene left out.
    lines: Option<Arc<OpSet>>,
    /// One price per set of `lines`, then per rough set, in paint order; empty when the pass
    /// cannot paint the item at Full, a skipped fill included.
    rough: Vec<Priced>,
    /// One price per outline set in list order, empty for a dot.
    outline: Vec<Priced>,
    fill: FillLook,
    /// The prices of its cut fill lines when `pools` refused them, else empty.
    refused_cut: Vec<Priced>,
    /// Whether the item lies inside the canvas, where a cut could save nothing; false for a dot.
    inside: bool,
}

/// A shape a gesture shows in place of its board version, or ahead of having one.
#[derive(Clone, Copy)]
struct Preview<'a> {
    element: &'a BoardItem,
    draft: &'a Draft,
    /// Its paint rank on the board once released, which orders its grant alone.
    rank: u32,
}

/// One frame's previews in the order they paint, and the stores that serve them alone.
///
/// The board's stores key on rank and scene generation, which no drag changes, so a preview priced
/// or cut through them would get its original's.
#[derive(Default)]
struct Previews<'a> {
    shown: Vec<Preview<'a>>,
    prices: PriceCache,
    cuts: CutStore,
}

impl<'a> Previews<'a> {
    /// `followers`, then `drawn` above them, each at the rank `scene` gives its original. A shape
    /// the scene does not hold yet ranks above every other.
    fn of(
        scene: &Scene,
        board: &'a Board,
        followers: &'a [(placemat_core::board::ElementId, Draft)],
        drawn: Option<&'a (BoardItem, Arc<Draft>)>,
    ) -> Self {
        let followers = followers
            .iter()
            .filter_map(|(id, draft)| Some((board.get(id)?, draft)));
        let drawn = drawn.map(|(e, draft)| (e, &**draft));
        let shown = followers.chain(drawn).map(|(element, draft)| Preview {
            element,
            draft,
            rank: scene.rank(&element.id).unwrap_or(u32::MAX),
        });
        Self {
            shown: shown.collect(),
            ..Self::default()
        }
    }
}

/// A visible element with the detail and label the frame budget granted it.
struct Planned<'a> {
    /// The element as the scene shows it. A preview's `rank` is its index in `Previews::shown`.
    v: Visible<'a>,
    item: Item<'a>,
    /// The element a preview shows, which the board holds otherwise or not at all; None for an
    /// element of the board.
    preview: Option<&'a BoardItem>,
    /// How its fill lines paint at Full.
    route: Route,
    /// The price on `route`. Its Full costs are a lower bound when `fill` was skipped, else exact.
    cost: Cost,
    grant: Grant,
    /// Whether the slot paid for it.
    by_slot: bool,
    fill: FillLook,
    /// The fill lines looked at that the scene left out.
    lines: Option<Arc<OpSet>>,
    /// `lines`, then each of `v.geometry.rough`'s sets, priced; empty when the item cannot paint
    /// at Full this frame, or its fill was skipped and `second_chance` did not look at it.
    rough: Vec<Priced>,
    /// Each of `v.geometry.outline`'s Stroke and Ink sets priced in outline order, empty when
    /// the item paints as a dot.
    simple: Vec<Priced>,
    /// The prices of its cut fill lines when the pools refused them, at its turn or in the late look,
    /// else empty.
    refused_cut: Vec<Priced>,
    /// The pools after its turn.
    #[cfg(test)]
    left: Left,
    /// What it was before it was raised after the pass; None for every item that was not.
    #[cfg(test)]
    raised: Option<Raised>,
    /// The pools once its fill was looked at after the pass; None for every item but that one.
    #[cfg(test)]
    late: Option<Left>,
}

/// An item raised after the pass, as the pass left it.
#[cfg(test)]
#[derive(Clone, Copy, Debug)]
struct Raised {
    was: Grant,
    /// What it charges at Full uncut.
    whole: PathCost,
    /// The pools at the end of the frame.
    left: Left,
}

impl Planned<'_> {
    /// The cost it is granted on: `cost`, but with natural detail Simple when its fill was
    /// skipped, so it is never offered Full on a lower bound.
    fn offered(&self) -> Cost {
        let mut cost = self.cost;
        if matches!(self.fill, FillLook::Skipped { .. }) {
            cost.natural = Detail::Simple;
        }
        cost
    }

    /// The sets the item paints at the granted detail, as many as were priced: at Full `lines`
    /// first, then what `paint::painted` chooses.
    fn sets(&self) -> impl Iterator<Item = &OpSet> {
        let detail = self.grant.detail;
        // `painted` yields Simple's sets in outline order through the same `simple_paints` filter
        // that built `simple`, so the two pair set for set.
        let priced: &[Priced] = match detail {
            Detail::Full => &self.rough,
            Detail::Simple => &self.simple,
            Detail::Dot | _ => &[],
        };
        let lines = self.lines.as_deref().filter(|_| detail == Detail::Full);
        lines
            .into_iter()
            .chain(paint::painted(self.v.geometry, detail))
            .take(priced.len())
    }

    /// The kept list in `culls` of the `index`th set `sets()` yields; None when all paint.
    fn kept<'c>(&self, culls: &'c Culls, index: usize) -> Option<&'c [u32]> {
        culls.kept(self.priced(index)?.culled)
    }

    /// The kept subpaths' starts of the `index`th set `sets()` yields, as `kept` gives its list.
    fn starts<'c>(&self, culls: &'c Culls, index: usize) -> Option<&'c [u32]> {
        culls.starts(self.priced(index)?.culled)
    }

    /// The dash pattern the price walk recorded for the `index`th set `sets()` yields.
    fn dash(&self, index: usize) -> Option<[f32; 2]> {
        self.priced(index)?.pattern()
    }

    /// The price of the `index`th set `sets()` yields at the granted detail.
    fn priced(&self, index: usize) -> Option<&Priced> {
        let priced = match self.grant.detail {
            Detail::Full => &self.rough,
            Detail::Simple => &self.simple,
            Detail::Dot | _ => return None,
        };
        priced.get(index)
    }

    /// How many of the sets painted at Full are fill lines; they come first.
    fn fill_sets(&self) -> usize {
        fill_lines(self.v.geometry, self.lines.as_deref()).len()
    }

    /// Whether the `index`th set `sets()` yields paints from the frame's `CutStore`.
    fn is_cut(&self, index: usize) -> bool {
        self.route == Route::Cut && self.grant.detail == Detail::Full && index < self.fill_sets()
    }

    /// The outline cache slot of the `index`th set `sets()` yields: its rank, its own list and
    /// its place there, counted at Simple among the outline sets Simple paints; None when that
    /// passes u32.
    fn slot(&self, index: usize) -> Option<Slot> {
        let (list, index) = match self.grant.detail {
            Detail::Simple => (List::Outline, index),
            Detail::Full | Detail::Dot | _ => match index.checked_sub(self.fill_sets()) {
                Some(after) => (List::Rough, after),
                None => (List::Fill, index),
            },
        };
        Some((self.v.rank, list, u32::try_from(index).ok()?))
    }
}

/// `list`'s sets of `g`, in paint order: `Fill` is `rough`'s leading `SetKind::Sketch` sets,
/// `Rough` the rest of it, `Outline` is `outline`.
fn list_sets(g: &Geometry, list: List) -> &[OpSet] {
    let fills = || {
        let lines = g.rough.iter().take_while(|s| s.kind == SetKind::Sketch);
        lines.count()
    };
    match list {
        List::Fill => &g.rough[..fills()],
        List::Rough => &g.rough[fills()..],
        List::Outline => &g.outline,
    }
}

/// The fill lines of `g`: `left_out`, those an outline scene lacks, or else its own.
fn fill_lines<'a>(g: &'a Geometry, left_out: Option<&'a OpSet>) -> &'a [OpSet] {
    left_out.map_or_else(|| list_sets(g, List::Fill), std::slice::from_ref)
}

/// `ops().len() / 2` over `lines`, saturating: each subpath is a move and a curve.
fn subpaths_of(lines: &[OpSet]) -> u32 {
    let counts = lines.iter().map(|s| s.ops().len() / 2);
    u32::try_from(counts.fold(0, usize::saturating_add)).unwrap_or(u32::MAX)
}

/// One op set's estimated instance bytes and shade this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Priced {
    bytes: u64,
    /// Curve-pixel evaluations the set may cost the GPU.
    shade: u64,
    /// Where the set's kept subpaths sit in the frame's `Culls`; `Culled::WHOLE` when all paint.
    culled: Culled,
    /// The `[on, off]` pattern the whole set dashes with, `[0, 0]` for none, as on `Entry`.
    dash: [f32; 2],
}

impl Priced {
    /// The dash pattern; None when the set strokes undashed.
    fn pattern(&self) -> Option<[f32; 2]> {
        (self.dash != [0.0; 2]).then_some(self.dash)
    }
}

/// What `sets` cost together, saturating.
fn total(sets: &[Priced]) -> PathCost {
    sets.iter().fold(PathCost::new(0, 0), |sum, p| {
        PathCost::new(
            sum.bytes.saturating_add(p.bytes),
            sum.shade.saturating_add(p.shade),
        )
    })
}

/// What an item costs at Full with its fill lines priced `fill` and its other rough sets `rest`,
/// saturating.
fn joined(fill: &[Priced], rest: &[Priced]) -> PathCost {
    let (fill, rest) = (total(fill), total(rest));
    PathCost::new(
        fill.bytes.saturating_add(rest.bytes),
        fill.shade.saturating_add(rest.shade),
    )
}

/// Where the frame paints: the canvas as the camera sees it, and the device scale.
#[derive(Clone, Copy, Debug)]
struct View {
    camera: Camera,
    viewport: (f64, f64),
    scale: f64,
    tags: TagColours,
    /// Which canvas the board colours are shown on.
    appearance: Appearance,
    /// The faces that registered, which pick the face each label paints in.
    faces: Faces,
    /// Whether the camera is still changing, which picks the size labels raster at.
    moving: bool,
}

/// The colour selection outlines, handle borders, the marquee and the bind hint paint in on
/// `appearance`'s canvas: a brighter green than the light theme's primary, so it holds 3:1
/// against both the canvas and black ink, and the primary teal in dark.
pub(crate) fn selection_colour(appearance: Appearance) -> Hsla {
    if appearance == Appearance::Light {
        gpui_kit::rgb(0x099268).into()
    } else {
        gpui_kit::rgb(0x20c997).into()
    }
}

/// The board appearance for the kit's theme mode.
pub(crate) fn appearance(mode: ThemeMode) -> Appearance {
    match mode {
        ThemeMode::Light => Appearance::Light,
        ThemeMode::Dark => Appearance::Dark,
    }
}

/// The colours a tag paints in: muted text on a muted background.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct TagColours {
    fg: Hsla,
    bg: Hsla,
}

/// Culls the scene through the camera, then prices each visible element and grants it what is
/// left of the frame budget, topmost first, then raises one item with what nobody took: one whose
/// fill was refused, or else one whose fill was skipped, or else the one whose cut was refused, at
/// that cut's closer price. When a cut pays from the slot, a second item may be raised beside it
/// within the slot's limits. Returns them in paint order. `drag` is a move preview: the offset in
/// world units and the selection it shifts. `hidden` are elements left out, as the original of a
/// resize or a following arrow, whose drafts paint in their place.
/// `previews` are such drafts, returned and granted among the rest at their board ranks and priced
/// and cut through their own stores.
/// Each set is priced through `prices`, which walks it only the first time it is seen at this
/// zoom. Fill lines the scene left out come from `fills`, built there when first looked at. `cuts`
/// is left holding the fills this frame cut to the canvas.
#[expect(
    clippy::too_many_arguments,
    reason = "one call site threading the frame's state"
)]
fn plan<'a>(
    scene: &'a Scene,
    board: &Board,
    view: View,
    drag: Option<((f64, f64), &'a Selection)>,
    hidden: &BTreeSet<placemat_core::board::ElementId>,
    previews: &mut Previews<'a>,
    prices: &mut PriceCache,
    fills: &mut FillStore,
    cuts: &mut CutStore,
) -> Vec<Planned<'a>> {
    let key = Key::new(scene.generation(), view.camera.zoom, view.scale);
    prices.begin(key);
    fills.begin();
    cuts.begin(key, clip_of(view));
    previews.prices.begin(key);
    previews.cuts.begin(key, clip_of(view));
    // One cull for both cases: a zero offset shifts nothing.
    let offset = drag.map_or((0.0, 0.0), |(offset, _)| offset);
    let moved =
        move |id: &placemat_core::board::ElementId| drag.is_some_and(|(_, s)| s.contains(id));
    let culled = frame::cull_moved(scene, view.camera, view.viewport, offset, moved);
    // One table serves every item's culled sets; its buffers survive from frame to frame.
    let mut culls = prices.take_culls();
    let mut shown: Vec<_> = culled
        .filter(|(v, _)| !hidden.contains(v.id))
        .map(|(v, item)| (v.rank, v, item, None))
        .collect();
    // A preview takes its turn where its element will once released, so letting go changes no
    // grant.
    if !previews.shown.is_empty() {
        let canvas = view.camera.view(view.viewport);
        let placed = (0_u32..).zip(&previews.shown).map(|(index, p)| {
            let v = p.draft.visible(&p.element.id, index);
            (p.rank, v, frame::item(&v, view.camera), Some(p.element))
        });
        shown.extend(placed.filter(|(_, v, ..)| v.bounds.intersects(&canvas)));
        shown.sort_by_key(|(rank, ..)| *rank);
    }
    // Granting as it prices tells each item what the ones above it left, so the pass never walks
    // a fill it could not grant anyway.
    let mut pools = Pools::default();
    let mut seen: Vec<Planned<'a>> = shown
        .into_iter()
        .rev()
        .map(|(_, v, item, preview)| {
            let natural = item.detail;
            let lookup = || preview.or_else(|| board.get(v.id));
            let (prices, cuts) = match preview {
                Some(_) => (&mut previews.prices, &mut previews.cuts),
                None => (&mut *prices, &mut *cuts),
            };
            let mut priced = price_sets(
                &v, natural, lookup, view, prices, fills, &mut culls, &mut pools,
            );
            let (route, source) = route(&v, &mut priced, lookup, view, cuts, &mut pools);
            let simple: Vec<Priced> = v
                .geometry
                .outline
                .iter()
                .zip(&priced.outline)
                .filter(|(s, _)| paint::simple_paints(s.kind))
                .map(|(_, p)| *p)
                .collect();
            let glyphs = v
                .geometry
                .label
                .as_ref()
                .filter(|l| label_px(l.world_size, view.camera.zoom).is_some())
                .map_or(0, label_cost);
            let full = match priced.fill {
                FillLook::Skipped { at_least } => at_least,
                FillLook::Absent | FillLook::Looked { .. } => total(&priced.rough),
            };
            let least = total(&simple);
            let cost = Cost::new(
                natural,
                full.bytes,
                least.bytes,
                glyphs,
                full.shade,
                least.shade,
            );
            let mut planned = Planned {
                v,
                item,
                preview,
                route,
                cost,
                grant: Grant::new(Detail::Dot, false),
                by_slot: false,
                fill: priced.fill,
                lines: priced.lines,
                rough: priced.rough,
                simple,
                refused_cut: priced.refused_cut,
                #[cfg(test)]
                left: pools.left(),
                #[cfg(test)]
                raised: None,
                #[cfg(test)]
                late: None,
            };
            let offered = planned.offered();
            // A grant from the pool may fall back on the slot, so only the pools say who took it.
            let spent = pools.slot_spent();
            planned.grant = match source {
                Source::Pool => pools.grant(&offered),
                Source::Slot => pools.grant_from_slot(&offered),
            };
            planned.by_slot = pools.slot_spent() != spent;
            #[cfg(test)]
            {
                planned.left = pools.left();
            }
            planned
        })
        .collect();
    upgrade(&mut seen, &mut pools);
    second_chance(
        &mut seen, board, view, previews, prices, fills, cuts, &mut culls, &mut pools,
    );
    closer_cut(&mut seen, view, previews, cuts, &mut pools);
    seen.reverse();
    prices.hold_culls(culls);
    fills.trim();
    cuts.trim();
    seen
}

/// Has the slot raise the topmost item of `seen`, topmost first, whose fill the pass looked at and
/// refused, if it fits. At most one, after every item has its grant, so nothing beneath pays for it.
/// One of at most [`SHADE_CUT_MAX`] leaves the slot alone.
fn upgrade(seen: &mut [Planned<'_>], pools: &mut Pools) {
    for p in seen {
        let lines = p.fill_sets();
        let looked = matches!(p.fill, FillLook::Looked { .. }) && lines > 0;
        let refused = looked && p.grant.detail != Detail::Full;
        if !refused || p.cost.full_shade <= SHADE_CUT_MAX {
            continue;
        }
        let cut = (!p.refused_cut.is_empty()).then(|| joined(&p.refused_cut, &p.rough[lines..]));
        let Some((route, cost, grant)) = raise(p, cut, pools) else {
            continue;
        };
        #[cfg(test)]
        {
            p.raised = Some(Raised {
                was: p.grant,
                whole: PathCost::new(p.cost.full, p.cost.full_shade),
                left: pools.left(),
            });
        }
        if route == Route::Cut {
            p.rough.splice(..lines, p.refused_cut.drain(..));
        }
        (p.route, p.cost, p.grant, p.by_slot) = (route, cost, grant, true);
        return;
    }
}

/// Has the free slot raise `p`, whose `cost` is its whole price, in the first form that `pools`
/// hold: whole while that is cheap, as `route` prefers, else `cut`, else whole. Returns how its fill
/// then paints, its price and its grant; None, with nothing changed, when no form fits.
fn raise(
    p: &Planned<'_>,
    cut: Option<PathCost>,
    pools: &mut Pools,
) -> Option<(Route, Cost, Grant)> {
    let whole = (Route::Whole, p.cost);
    let cheap = (p.cost.full_shade <= SHADE_WHOLE_MAX).then_some(whole);
    let cut = cut.map(|form| (Route::Cut, at_full(p.cost, form)));
    let mut forms = [cheap, cut, Some(whole)].into_iter().flatten();
    forms.find_map(|(route, cost)| Some((route, cost, pools.upgrade(p.grant, &cost)?)))
}

/// `cost` with `form` as its price at Full.
fn at_full(mut cost: Cost, form: PathCost) -> Cost {
    (cost.full, cost.full_shade) = (form.bytes, form.shade);
    cost
}

/// Looks at one fill the pass skipped, that of the topmost item in `seen` whose outline charges
/// over [`SHADE_CUT_MAX`] and fits the free slot and the bytes left, and raises the item if they
/// can pay for its hatching. No second one is tried, and no other item's grant changes. A preview
/// is looked at through the stores of `previews`.
#[expect(
    clippy::too_many_arguments,
    reason = "one call site threading the frame's state"
)]
fn second_chance(
    seen: &mut [Planned<'_>],
    board: &Board,
    view: View,
    previews: &mut Previews<'_>,
    prices: &mut PriceCache,
    fills: &mut FillStore,
    cuts: &mut CutStore,
    culls: &mut Culls,
    pools: &mut Pools,
) {
    if !pools.may_look() {
        return;
    }
    // A skipped item's Full cost is its outline's, the least its hatching could charge.
    let candidate = |p: &&mut Planned<'_>| {
        let FillLook::Skipped { at_least } = p.fill else {
            return false;
        };
        p.cost.natural == Detail::Full
            && at_least.shade > SHADE_CUT_MAX
            && pools.slot_holds(p.grant, &p.cost)
    };
    let Some(p) = seen.iter_mut().find(candidate) else {
        return;
    };
    let (prices, cuts) = match p.preview {
        Some(_) => (&mut previews.prices, &mut previews.cuts),
        None => (prices, cuts),
    };
    // Looked at as `price_sets` does: built if the scene left it out, and always counted.
    if let Some(key) = &p.v.fill {
        p.lines = fills.look(key);
        if p.lines.is_none() {
            pools.look(FAILED_SUBPATHS);
            #[cfg(test)]
            {
                p.late = Some(pools.left());
            }
            return;
        }
    }
    let lines = fill_lines(p.v.geometry, p.lines.as_deref());
    let subpaths = u64::from(prices.fill_subpaths(p.v.rank, || subpaths_of(lines)));
    pools.look(subpaths);
    p.fill = FillLook::Looked { subpaths };
    // The pass dropped the rough sets' prices with the skipped fill, but the cache holds them.
    let (id, preview) = (p.v.id, p.preview);
    let lookup = || preview.or_else(|| board.get(id));
    let inside = within(item_reach(&p.v, view), clip_of(view));
    let mut priced =
        |list, sets| cached_list(prices, (list, sets), &p.v, lookup, view, inside, culls);
    p.rough = priced(List::Fill, lines);
    p.rough.append(&mut priced(
        List::Rough,
        list_sets(p.v.geometry, List::Rough),
    ));
    let whole = total(&p.rough);
    (p.cost.full, p.cost.full_shade) = (whole.bytes, whole.shade);
    // The fill is cut only where a cheap whole does not fit, which `raise` would grant first.
    let cheap = whole.shade <= SHADE_WHOLE_MAX && pools.slot_holds(p.grant, &p.cost);
    let cut = if cheap || inside || !pools.may_cut() {
        None
    } else {
        cut_prices(&p.v, lines, lookup, view, cuts)
    };
    let form = cut.as_ref().map(|cut| joined(cut, &p.rough[lines.len()..]));
    let raised = raise(p, form, pools);
    let by_cut = matches!(raised, Some((Route::Cut, ..)));
    if cut.is_some() && !by_cut {
        pools.end_cuts();
    }
    if let Some((route, cost, grant)) = raised {
        #[cfg(test)]
        {
            p.raised = Some(Raised {
                was: p.grant,
                whole,
                left: pools.left(),
            });
        }
        if let Some(cut) = cut.filter(|_| by_cut) {
            p.rough.splice(..lines.len(), cut);
        }
        (p.route, p.cost, p.grant, p.by_slot) = (route, cost, grant, true);
    } else {
        // Kept for `closer_cut`.
        p.refused_cut = cut.unwrap_or_default();
    }
    #[cfg(test)]
    {
        p.late = Some(pools.left());
    }
}

#[cfg(test)]
thread_local! {
    /// Set by a test to plan without the closer price of a cut.
    static SLOT_PRICE_OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// `cut`, an item's price with its fill cut, at what `cuts` says that cut charges the free slot;
/// `rest` are its other rough sets. None when the store gives no `slot_shade` for `rank`.
fn slot_form(
    cuts: &CutStore,
    rank: u32,
    view: View,
    cut: PathCost,
    rest: &[Priced],
) -> Option<PathCost> {
    #[cfg(test)]
    if SLOT_PRICE_OFF.get() {
        return None;
    }
    let shade = cuts.slot_shade(rank, clip_of(view))?;
    Some(PathCost::new(
        cut.bytes,
        shade.saturating_add(total(rest).shade),
    ))
}

#[cfg(test)]
thread_local! {
    /// Set by a test to plan without a second item beside the slot's payer.
    static SHARE_OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// What the item the slot paid for took of it, read from the store it was cut in. None when it is not
/// a hatched cut, or when that store has no price for it.
fn slot_use(
    payer: &Planned<'_>,
    view: View,
    previews: &Previews<'_>,
    cuts: &CutStore,
) -> Option<SlotUse> {
    #[cfg(test)]
    if SHARE_OFF.get() {
        return None;
    }
    if payer.route != Route::Cut || payer.grant.detail != Detail::Full {
        return None;
    }
    let (cuts, rank) = (payer.preview.map_or(cuts, |_| &previews.cuts), payer.v.rank);
    // Its fill lines already carry their cut's prices, so only the sets after them are added.
    let rest = total(&payer.rough[payer.fill_sets()..]);
    let shade = cuts.slot_shade(rank, clip_of(view))?;
    Some(SlotUse::new(
        cuts.line(rank)?,
        shade.saturating_add(rest.shade),
    ))
}

/// Raises the one item whose cut was refused, at that cut's closer price: the slot pays if nothing
/// took it, else the item may share the limits of the slot's payer, if that is cut too. It comes
/// after every other step, so it takes no hatching from another item.
fn closer_cut(
    seen: &mut [Planned<'_>],
    view: View,
    previews: &Previews<'_>,
    cuts: &CutStore,
    pools: &mut Pools,
) {
    let payer = seen.iter().find(|p| p.by_slot);
    let used = payer.map(|payer| slot_use(payer, view, previews, cuts));
    // The first refused cut ends cutting, so there is never a second one.
    let lost = |p: &&mut Planned<'_>| {
        let refused = !p.refused_cut.is_empty() && p.grant.detail != Detail::Full;
        refused && p.cost.full_shade > SHADE_CUT_MAX
    };
    let Some(p) = seen.iter_mut().find(lost) else {
        return;
    };
    let cuts = p.preview.map_or(cuts, |_| &previews.cuts);
    let lines = p.fill_sets();
    let rest = &p.rough[lines..];
    let cut = joined(&p.refused_cut, rest);
    let Some(form) = slot_form(cuts, p.v.rank, view, cut, rest) else {
        return;
    };
    let cost = at_full(p.cost, form);
    let grant = match used {
        None => pools.upgrade_cut(p.grant, &cost),
        Some(used) => used
            .zip(cuts.line(p.v.rank))
            .and_then(|(used, line)| pools.share_cut(p.grant, &cost, line, used)),
    };
    let Some(grant) = grant else {
        return;
    };
    #[cfg(test)]
    {
        p.raised = Some(Raised {
            was: p.grant,
            whole: PathCost::new(p.cost.full, p.cost.full_shade),
            left: pools.left(),
        });
    }
    p.rough.splice(..lines, p.refused_cut.drain(..));
    (p.route, p.cost, p.grant) = (Route::Cut, cost, grant);
    p.by_slot = used.is_none();
}

/// Prices the sets an item at `natural` detail could paint with what `pools` has left: `rough` for
/// Full, `outline` for Full or Simple; a dot prices nothing. Its fill lines are skipped when the
/// rough sets alone no longer fit or the frame has looked at its limit of fills, else counted in
/// `pools`. Lines the scene left out are taken from `fills` only once they are looked at; a build
/// that fails counts `FAILED_SUBPATHS` and leaves the rough sets, and later frames find no fill to
/// look at. `lookup` finds the element on the board, called at most once per call, when a list
/// misses or a set first walks its records; so a frame whose lists all hit may still call it. Each
/// culled set's kept subpaths go to `culls`.
#[expect(
    clippy::too_many_arguments,
    reason = "one call site threading the frame's state"
)]
fn price_sets<'b>(
    v: &Visible<'_>,
    natural: Detail,
    lookup: impl Fn() -> Option<&'b BoardItem>,
    view: View,
    prices: &mut PriceCache,
    fills: &mut FillStore,
    culls: &mut Culls,
    pools: &mut Pools,
) -> ItemPrices {
    let mut item = ItemPrices {
        rough: Vec::new(),
        outline: Vec::new(),
        fill: FillLook::Absent,
        lines: None,
        refused_cut: Vec::new(),
        inside: false,
    };
    if !matches!(natural, Detail::Full | Detail::Simple) {
        return item;
    }
    // The lists of a Full item share the one lookup, which a hit on all of them never makes.
    let found = OnceCell::new();
    let element = || *found.get_or_init(&lookup);
    // Whether the item lies inside the canvas is decided once here, so a dot pays nothing.
    let inside = within(item_reach(v, view), clip_of(view));
    item.inside = inside;
    let mut priced = |prices: &mut PriceCache, list, sets: &[OpSet]| {
        cached_list(prices, (list, sets), v, element, view, inside, culls)
    };
    let own = |list| list_sets(v.geometry, list);
    item.outline = priced(prices, List::Outline, own(List::Outline));
    if natural != Detail::Full {
        return item;
    }
    let mut rough = priced(prices, List::Rough, own(List::Rough));
    let left_out = v.fill.filter(|key| !fills.failed(key));
    if left_out.is_none() && own(List::Fill).is_empty() {
        item.rough = rough;
        return item;
    }
    // Full costs at least its rough sets, so when they alone do not fit the fill cannot matter.
    let at_least = total(&rough);
    if !pools.fits(at_least.bytes, at_least.shade) || !pools.may_look() {
        item.fill = FillLook::Skipped { at_least };
        return item;
    }
    // Only here is a missing fill built, so a skipped one costs nothing.
    if let Some(key) = &left_out {
        item.lines = fills.look(key);
        if item.lines.is_none() {
            pools.look(FAILED_SUBPATHS);
            item.fill = FillLook::Looked {
                subpaths: FAILED_SUBPATHS,
            };
            item.rough = rough;
            return item;
        }
    }
    let lines = fill_lines(v.geometry, item.lines.as_deref());
    // A cached fill counts too, so what a frame cuts does not depend on the frames before it.
    let subpaths = u64::from(prices.fill_subpaths(v.rank, || subpaths_of(lines)));
    pools.look(subpaths);
    item.fill = FillLook::Looked { subpaths };
    // Fill lines paint first, so the joined prices pair with `Planned::sets` set for set.
    item.rough = priced(prices, List::Fill, lines);
    item.rough.append(&mut rough);
    item
}

/// Picks how `v`'s fill lines paint with what `pools` has left, and what pays for the item. On the
/// cut route it replaces their prices in `priced` by the cut's. Whole while that fits and is cheap;
/// else cut, if the item reaches off the canvas and `pools` grants the cut; else whole again, for
/// the pools to grant or step down. The first cut refused ends cutting for the frame, and its
/// prices are kept in `priced` for `upgrade` and `closer_cut`. The slot is named only for a cut that
/// would leave the pool less than its reserve.
fn route<'b>(
    v: &Visible<'_>,
    priced: &mut ItemPrices,
    lookup: impl Fn() -> Option<&'b BoardItem>,
    view: View,
    cuts: &mut CutStore,
    pools: &mut Pools,
) -> (Route, Source) {
    let lines = fill_lines(v.geometry, priced.lines.as_deref());
    // A skipped fill, or one that would not build, has no line prices to replace.
    if !matches!(priced.fill, FillLook::Looked { .. }) || lines.is_empty() {
        return (Route::Whole, Source::Pool);
    }
    let whole = total(&priced.rough);
    let cheap = whole.shade <= SHADE_WHOLE_MAX && pools.fits(whole.bytes, whole.shade);
    if cheap || priced.inside || !pools.may_cut() {
        return (Route::Whole, Source::Pool);
    }
    let Some(cut) = cut_prices(v, lines, lookup, view, cuts) else {
        return (Route::Whole, Source::Pool);
    };
    let cost = joined(&cut, &priced.rough[lines.len()..]);
    if !pools.fits_cut(cost.bytes, cost.shade) {
        pools.end_cuts();
        priced.refused_cut = cut;
        return (Route::Whole, Source::Pool);
    }
    priced.rough.splice(..lines.len(), cut);
    let source = if pools.keeps_reserve(cost.shade) {
        Source::Pool
    } else {
        Source::Slot
    };
    (Route::Cut, source)
}

/// The prices of `lines`, `v`'s fill, cut to the canvas, one per set, with the cuts left in `cuts`;
/// None for an element gone from the board.
fn cut_prices<'b>(
    v: &Visible<'_>,
    lines: &[OpSet],
    lookup: impl Fn() -> Option<&'b BoardItem>,
    view: View,
    cuts: &mut CutStore,
) -> Option<Vec<Priced>> {
    let e = lookup()?;
    let (x, y) = view.camera.to_screen(v.origin);
    let anchor = (x * view.scale, y * view.scale);
    let clip = clip_of(view);
    let pen = Pen {
        width: sketch_px(e.stroke.width, view.camera.zoom),
        zoom: view.camera.zoom,
        scale: view.scale,
    };
    let make = || {
        let cut = |set| {
            let cut = Cut::new(set, pen, anchor, clip);
            let cost = cut.cost(anchor, clip);
            (cut, cost)
        };
        lines.iter().map(cut).collect()
    };
    let prices = cuts.prices(v.rank, anchor, make);
    let priced = prices.map(|c| Priced {
        bytes: c.bytes,
        shade: c.shade,
        culled: Culled::WHOLE,
        dash: [0.0; 2],
    });
    Some(priced.collect())
}

/// Prices `sets`, `v`'s sets of `list`, in list order through `prices`. A miss walks every set
/// whole, a set already crossing the canvas edge in the same walk as its subpaths, and a set
/// crossing on a later frame walks its subpaths then, once; only those call `element`. An
/// element gone from the board prices nothing. Each culled set's kept subpaths are appended
/// to `culls`, which its price points into. `inside` says the item's reach lies inside the
/// canvas, as `price_sets` decides it.
fn cached_list<'b>(
    prices: &mut PriceCache,
    (list, sets): (List, &[OpSet]),
    v: &Visible<'_>,
    element: impl Fn() -> Option<&'b BoardItem>,
    view: View,
    inside: bool,
    culls: &mut Culls,
) -> Vec<Priced> {
    // Walks are pan-invariant relative to the item origin, so entries are keyed to that
    // origin in device px and translated to wherever the item sits this frame.
    let (sx, sy) = view.camera.to_screen(v.origin);
    let anchor = (sx * view.scale, sy * view.scale);
    let spine = v.geometry.spine.as_ref();
    let clip = clip_of(view);
    let mut priced = Vec::with_capacity(sets.len());
    let mut parts = Vec::new();
    let mut starts = Vec::new();
    prices.costs(
        v.rank,
        list,
        anchor,
        clip,
        inside,
        |out| {
            let Some(e) = element() else {
                return;
            };
            // Records are left pending for an item wholly inside the canvas: none of its sets
            // can cross, and most never will. Otherwise a set already crossing walks its parts
            // in the same walk as its entry, sparing the lazy walk a second pass this frame.
            if inside {
                for set in sets {
                    let sh = shape(set, spine, &e.stroke, v.origin, view);
                    let entry = Entry::new(sh.curves, sh.bounds, sh.l1, anchor).with_dash(sh.dash);
                    out.push(entry, []);
                }
                return;
            }
            let (mut parts, mut starts) = (Vec::new(), Vec::new());
            for set in sets {
                parts.clear();
                starts.clear();
                let sh = shape_parts(
                    set,
                    spine,
                    &e.stroke,
                    v.origin,
                    view,
                    &mut parts,
                    &mut starts,
                );
                let entry = Entry::new(sh.curves, sh.bounds, sh.l1, anchor).with_dash(sh.dash);
                if crosses(sh.bounds, clip) {
                    let records = parts
                        .iter()
                        .zip(&starts)
                        .map(|(p, &start)| Record::new(p.curves, p.bounds, p.l1, anchor, start));
                    out.push_walked(entry, records);
                } else {
                    out.push(entry, []);
                }
            }
        },
        |i, out| {
            let (Some(e), Some(set)) = (element(), sets.get(i)) else {
                return;
            };
            parts.clear();
            starts.clear();
            shape_parts(
                set,
                spine,
                &e.stroke,
                v.origin,
                view,
                &mut parts,
                &mut starts,
            );
            let records = parts
                .iter()
                .zip(&starts)
                .map(|(p, &start)| Record::new(p.curves, p.bounds, p.l1, anchor, start));
            out.extend(records);
        },
        |c, kept, dash| {
            priced.push(Priced {
                bytes: c.bytes,
                shade: c.shade,
                culled: kept.map_or(Culled::WHOLE, |(kept, starts)| culls.push(kept, starts)),
                dash: dash.unwrap_or([0.0; 2]),
            })
        },
    );
    priced
}

/// `v`'s world bounds on the canvas in device px, grown by CULL_PX: every set box of the item
/// lies within it, which `every_set_box_lies_within_its_item_reach` pins.
fn item_reach(v: &Visible<'_>, view: View) -> Rect {
    let (x0, y0) = view.camera.to_screen((v.bounds.x0, v.bounds.y0));
    let (x1, y1) = view.camera.to_screen((v.bounds.x1, v.bounds.y1));
    let s = view.scale;
    Rect::new(
        x0 * s - CULL_PX,
        y0 * s - CULL_PX,
        x1 * s + CULL_PX,
        y1 * s + CULL_PX,
    )
}

/// The canvas in device px, which every price clips its box to.
fn clip_of(view: View) -> Rect {
    Rect::new(
        0.0,
        0.0,
        view.viewport.0 * view.scale,
        view.viewport.1 * view.scale,
    )
}

/// The set's curve bound, device box, L1 length and the dash pattern it strokes with, from
/// one walk.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Shape {
    curves: u64,
    bounds: Rect,
    l1: f64,
    dash: Option<[f32; 2]>,
}

/// What `set` paints, from which origin, and how: thin ink strokes its `spine` (or its polygon
/// when it has none); every other set paints its own ops. The origin is that of the returned
/// set, placed in the element's `origin`.
fn painted_ops<'a>(
    set: &'a OpSet,
    spine: Option<&'a OpSet>,
    stroke: &Stroke,
    origin: (f64, f64),
    zoom: f64,
) -> (&'a OpSet, (f64, f64), Paint) {
    let (paint, thin) = set_paint(set.kind, stroke, zoom);
    let painted = if thin { spine.unwrap_or(set) } else { set };
    (painted, painted.origin_in(origin), paint)
}

/// The step `set` thins its painted ops by: `paint::thin_step` when it paints as thin ink,
/// else 0, which keeps every op.
fn thin_step_of(set: &OpSet, stroke: &Stroke, zoom: f64, scale: f64) -> f64 {
    if set_paint(set.kind, stroke, zoom).1 {
        paint::thin_step(zoom, scale)
    } else {
        0.0
    }
}

/// Prices `set` as `path_of` builds it; `spine` is its geometry's, which thin ink paints.
fn shape(
    set: &OpSet,
    spine: Option<&OpSet>,
    stroke: &Stroke,
    origin: (f64, f64),
    view: View,
) -> Shape {
    let zoom = view.camera.zoom;
    let (drawn, at, painted) = painted_ops(set, spine, stroke, origin, zoom);
    let step = thin_step_of(set, stroke, zoom, view.scale);
    let ops = paint::thinned(drawn.ops(), step);
    let w = paint::walk(ops, at, view.camera, view.scale);
    #[cfg(test)]
    count_fill(set, &w);
    let dash = dash_of(painted, stroke, zoom, || w.len as f32);
    shape_of(&w, w.subpaths, painted, dash, view.scale)
}

/// `shape`'s whole-set Shape, bit for bit, from one `paint::walk_runs`; pushes one Shape per
/// subpath (one subpath each, dashed as the whole set decides) to `parts`, in order, and the
/// index into the painted set's unthinned ops each opens at to `starts`, index for index.
fn shape_parts(
    set: &OpSet,
    spine: Option<&OpSet>,
    stroke: &Stroke,
    origin: (f64, f64),
    view: View,
    parts: &mut Vec<Shape>,
    starts: &mut Vec<u32>,
) -> Shape {
    let zoom = view.camera.zoom;
    let (drawn, at, painted) = painted_ops(set, spine, stroke, origin, zoom);
    let step = thin_step_of(set, stroke, zoom, view.scale);
    let mut walks = Vec::new();
    let w = paint::walk_runs(drawn.ops(), step, at, view.camera, view.scale, &mut walks);
    #[cfg(test)]
    count_fill(set, &w);
    let dash = dash_of(painted, stroke, zoom, || w.len as f32);
    let (first_part, first_start) = (parts.len(), starts.len());
    for (start, part) in &walks {
        // A start past u32 drops every record of the set, which then prices whole.
        let Ok(start) = u32::try_from(*start) else {
            parts.truncate(first_part);
            starts.truncate(first_start);
            break;
        };
        parts.push(shape_of(part, 1, painted, dash, view.scale));
        starts.push(start);
    }
    shape_of(&w, w.subpaths, painted, dash, view.scale)
}

/// The price of a walk painted as `painted` with `dash`, counting `subpaths` subpaths; the
/// dash count comes from the walk's own length.
fn shape_of(
    w: &paint::Walk,
    subpaths: u64,
    painted: Paint,
    dash: Option<[f32; 2]>,
    scale: f64,
) -> Shape {
    let len = w.len as f32;
    let (width, filled) = match painted {
        Paint::Stroke { width, .. } => (width, false),
        Paint::Fill { .. } | _ => (0.0, true),
    };
    let dashes = dash.map_or(0.0, |[on, off]| len / (on + off));
    let s = scale;
    // Fills list their own curves; strokes, thin ink included, their flattened outline.
    let curves = if filled {
        w.fill_curves
    } else {
        stroke_curves(w.segments, subpaths, dashes, width)
    };
    // A stroke reaches half its width past the control points.
    let half = f64::from(width) / 2.0;
    let b = w.bounds.unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0));
    let bounds = Rect::new(
        (b.x0 - half) * s,
        (b.y0 - half) * s,
        (b.x1 + half) * s,
        (b.y1 + half) * s,
    );
    let l1 = if filled {
        w.l1 * s
    } else {
        stroke_l1(
            w.l1 * s,
            f64::from(width) * s,
            w.segments,
            subpaths,
            dashes,
            round_caps(width),
        )
    };
    Shape {
        curves,
        bounds,
        l1,
        dash,
    }
}

/// The `[on, off]` pattern `paint` dashes with along a path `len` px long, decided as the
/// export decides it: a stroke whose Paint is dashed, in the element's dash style, scaled from
/// the stored width at `zoom` rather than the wider width the dash paints at.
fn dash_of(
    paint: Paint,
    stroke: &Stroke,
    zoom: f64,
    len: impl FnOnce() -> f32,
) -> Option<[f32; 2]> {
    match paint {
        Paint::Stroke { dashed: true, .. } => {
            dash_array(stroke.dash, stroke_px(stroke.width, zoom), len())
        }
        Paint::Stroke { .. } | Paint::Fill { .. } | _ => None,
    }
}

/// `set`'s price from a fresh walk, which every cached price must cover and the painted
/// listing must stay within. With `kept`, each kept run is walked alone from the set's own
/// ops and priced over the union of their boxes; an empty list prices zero.
#[cfg(test)]
fn price(
    set: &OpSet,
    spine: Option<&OpSet>,
    stroke: &Stroke,
    origin: (f64, f64),
    view: View,
    kept: Option<&[u32]>,
) -> Priced {
    use crate::viewer::budget::path_cost;
    let clip = clip_of(view);
    let painted = painted_ops(set, spine, stroke, origin, view.camera.zoom);
    let dash = walked_dash(set, stroke, painted, view.camera, view.scale);
    let c = match kept {
        None => {
            let sh = shape(set, spine, stroke, origin, view);
            path_cost(sh.curves, sh.bounds, sh.l1, clip)
        }
        Some(kept) => {
            let zoom = view.camera.zoom;
            let (drawn, at, painted) = painted_ops(set, spine, stroke, origin, zoom);
            let step = thin_step_of(set, stroke, zoom, view.scale);
            let ops = || paint::thinned(drawn.ops(), step);
            let whole = paint::walk(ops(), at, view.camera, view.scale);
            let dash = dash_of(painted, stroke, zoom, || whole.len as f32);
            // One pass sorts each op into its kept run; each run is then walked alone, in kept order.
            let mut runs: Vec<Vec<_>> = kept.iter().map(|_| Vec::new()).collect();
            for (at_run, op) in paint::runs(ops()) {
                if let Ok(k) = kept.binary_search(&at_run)
                    && let Some(run) = runs.get_mut(k)
                {
                    run.push(op);
                }
            }
            let mut sum: Option<(u64, f64, Rect)> = None;
            for run in runs {
                let w = paint::walk(run, at, view.camera, view.scale);
                let sh = shape_of(&w, 1, painted, dash, view.scale);
                sum = Some(match sum {
                    None => (sh.curves, sh.l1, sh.bounds),
                    Some((c, l, u)) => {
                        (c.saturating_add(sh.curves), l + sh.l1, u.union(&sh.bounds))
                    }
                });
            }
            match sum {
                None => PathCost::new(0, 0),
                Some((curves, l1, union)) => path_cost(curves, union, l1, clip),
            }
        }
    };
    Priced {
        bytes: c.bytes,
        shade: c.shade,
        culled: Culled::WHOLE,
        dash: dash.unwrap_or([0.0; 2]),
    }
}

/// Appends what `e` paints at its granted detail: its op sets and, if granted and `label`
/// allows, its label, or a dot.
#[expect(
    clippy::too_many_arguments,
    reason = "one call site threading the frame's state"
)]
fn build(
    draws: &mut Vec<Draw>,
    outlines: &mut OutlineCache,
    cuts: &mut CutStore,
    p: &Planned<'_>,
    culls: &Culls,
    e: &BoardItem,
    label: bool,
    view: View,
    corner: (f32, f32),
    window: &mut Window,
) {
    let v = &p.v;
    let stroke = e.stroke;
    if matches!(p.grant.detail, Detail::Dot) {
        draws.push(dot(p, &stroke, view, corner));
        return;
    }
    let fill = fill_of(&e.kind);
    // Enumerate before the ink skip, so each index is the set's place in `paint::painted`.
    for (index, set) in p.sets().enumerate() {
        let Some(colour) = ink(set.kind, &stroke, fill, view.appearance) else {
            continue;
        };
        if let Some(path) = set_path(outlines, cuts, p, culls, index, set, e, view, corner) {
            draws.push(Draw::Path(path, colour));
        }
    }
    if let Some(label) = v.geometry.label.as_ref().filter(|_| label && p.grant.label) {
        let align = text_align(label.align);
        label_lines(draws, label, align, &stroke, v.origin, view, corner, window);
    }
}

/// `set`, the `index`th set `p` paints, as a path in window px: from `cuts` when it is a cut fill,
/// which `outlines` never sees, else by `cached_path`.
#[expect(
    clippy::too_many_arguments,
    reason = "the frame's state, threaded from build and the bench"
)]
fn set_path(
    outlines: &mut OutlineCache,
    cuts: &mut CutStore,
    p: &Planned<'_>,
    culls: &Culls,
    index: usize,
    set: &OpSet,
    e: &BoardItem,
    view: View,
    corner: (f32, f32),
) -> Option<Path> {
    if p.is_cut(index) {
        return cuts.path(p.v.rank, index, corner);
    }
    cached_path(outlines, p, culls, index, set, e, view, corner)
}

/// `set`, the `index`th set `p` paints, as a path in window px through `outlines`: under a
/// new key built direct as `path_of` builds it; once the key holds, traced into an outline on
/// a miss and placed at its anchor's offset. Its kept subpaths are read from `culls`, the
/// table `p` was planned into. An index past u32 builds uncached.
#[expect(
    clippy::too_many_arguments,
    reason = "the frame's state, threaded from build and the bench"
)]
fn cached_path(
    outlines: &mut OutlineCache,
    p: &Planned<'_>,
    culls: &Culls,
    index: usize,
    set: &OpSet,
    e: &BoardItem,
    view: View,
    corner: (f32, f32),
) -> Option<Path> {
    let (v, camera, scale) = (&p.v, view.camera, view.scale);
    let painted = painted_ops(
        set,
        v.geometry.spine.as_ref(),
        &e.stroke,
        v.origin,
        camera.zoom,
    );
    let offset = offset_of(corner, camera.to_screen(painted.1));
    let dash = p.dash(index);
    let prepared = || traced(set, &e.stroke, painted, camera, scale, dash);
    let (kept, starts) = (p.kept(culls, index), p.starts(culls, index));
    if kept.is_some_and(<[u32]>::is_empty) {
        return None;
    }
    let Some(slot) = p.slot(index) else {
        return prepared().place(offset, kept, starts);
    };
    outlines.path(
        slot,
        offset,
        kept,
        |parts| prepared().trace_parts(kept, parts),
        || prepared().place(offset, kept, starts),
    )
}

/// The dot `p` shrinks to: a `DOT_PX` square centred on its screen box, offset by `corner`,
/// in its stroke colour as `view.appearance` shows it.
fn dot(p: &Planned<'_>, stroke: &Stroke, view: View, corner: (f32, f32)) -> Draw {
    let item = &p.item;
    let (x, y) = (
        corner.0 + ((item.screen.x0 + item.screen.x1) / 2.0) as f32,
        corner.1 + ((item.screen.y0 + item.screen.y1) / 2.0) as f32,
    );
    let at = Bounds::new(
        point(px(x - DOT_PX / 2.0), px(y - DOT_PX / 2.0)),
        size(px(DOT_PX), px(DOT_PX)),
    );
    Draw::Dot(at, paint::rgba(stroke.colour.shown(view.appearance)))
}

/// The canvas-relative rectangle `r` in window pixels, with `corner` the canvas origin.
fn on_canvas(r: Rect, corner: (f32, f32)) -> Bounds<Pixels> {
    Bounds::new(
        point(px(corner.0 + r.x0 as f32), px(corner.1 + r.y0 as f32)),
        size(px(r.width() as f32), px(r.height() as f32)),
    )
}

/// The canvas-relative box the bind hint paints for `target`: its painted item's screen box
/// grown by OUTLINE_GAP_PX; None when the target is not among `items`.
fn hint_box(items: &[Item<'_>], target: &placemat_core::board::ElementId) -> Option<Rect> {
    let g = OUTLINE_GAP_PX;
    let s = items.iter().find(|i| i.id == target)?.screen;
    Some(Rect::new(s.x0 - g, s.y0 - g, s.x1 + g, s.y1 + g))
}

/// The selection outline quads and the marquee in window pixels: each selected item's screen
/// box grown by `OUTLINE_GAP_PX`, except that `focus`'s own outline replaces its item's when
/// it has one, then grown by half the border so the inset line centres on the handle squares;
/// and `marquee` (world units) mapped through `camera`; `corner` is the canvas origin.
fn overlay(
    items: &[Item<'_>],
    selection: &Selection,
    focus: Option<&Focus>,
    marquee: Option<Rect>,
    camera: Camera,
    corner: (f32, f32),
) -> (Vec<Bounds<Pixels>>, Option<Bounds<Pixels>>) {
    let replaced = focus.and_then(|f| f.outline.map(|o| (&f.id, o)));
    let grow = |r: Rect, g: f64| Rect::new(r.x0 - g, r.y0 - g, r.x1 + g, r.y1 + g);
    let outlines = items
        .iter()
        .filter(|i| selection.contains(i.id))
        .filter(|i| replaced.is_none_or(|(id, _)| id != i.id))
        .map(|i| grow(i.screen, OUTLINE_GAP_PX))
        .chain(replaced.map(|(_, o)| o))
        .map(|r| on_canvas(grow(r, OUTLINE_BORDER_PX / 2.0), corner))
        .collect();
    let marquee = marquee.map(|m| {
        let (x0, y0) = camera.to_screen((m.x0, m.y0));
        let (x1, y1) = camera.to_screen((m.x1, m.y1));
        on_canvas(Rect::new(x0, y0, x1, y1), corner)
    });
    (outlines, marquee)
}

/// The colour a set of `kind` paints in on `appearance`'s canvas: outlines and heads in
/// the stroke colour, fills and fill lines in the fill colour, None when there is no fill.
fn ink(kind: SetKind, stroke: &Stroke, fill: Fill, appearance: Appearance) -> Option<Rgba> {
    set_colour(kind, stroke, fill).map(|c| paint::rgba(c.shown(appearance)))
}

/// Builds one op set as a canvas path in window pixels in one pass: strokes (thin ink as its
/// `spine`) are their placed points stroked by GPUI, dashed as their Paint says; fills build
/// their outline at the offset. None when a placed point is non-finite or the builder
/// rejects it.
#[cfg(test)]
fn path_of(
    set: &OpSet,
    spine: Option<&OpSet>,
    stroke: &Stroke,
    origin: (f64, f64),
    camera: Camera,
    corner: (f32, f32),
    scale: f64,
) -> Option<Path> {
    let painted = painted_ops(set, spine, stroke, origin, camera.zoom);
    let dash = walked_dash(set, stroke, painted, camera, scale);
    path_kept(
        set, spine, stroke, origin, camera, corner, scale, None, None, dash,
    )
}

/// `path_of` with a kept list and the set's `dash` pattern: only the `kept` subpaths paint, as
/// they paint in the whole set, and an empty list paints nothing before any trace. With
/// `starts`, their runs are read from where each opens rather than by walking the set.
#[cfg(test)]
#[expect(
    clippy::too_many_arguments,
    reason = "path_of's arguments, the kept list, its starts and the set's dash"
)]
fn path_kept(
    set: &OpSet,
    spine: Option<&OpSet>,
    stroke: &Stroke,
    origin: (f64, f64),
    camera: Camera,
    corner: (f32, f32),
    scale: f64,
    kept: Option<&[u32]>,
    starts: Option<&[u32]>,
    dash: Option<[f32; 2]>,
) -> Option<Path> {
    let painted = painted_ops(set, spine, stroke, origin, camera.zoom);
    let offset = offset_of(corner, camera.to_screen(painted.1));
    traced(set, stroke, painted, camera, scale, dash).place(offset, kept, starts)
}

/// `set`'s outline for the cache: strokes stroked once by tiny-skia as GPUI would, fills
/// keeping their rule, relative to `anchor_of`. Paints what `path_of` does, to rounding.
#[cfg(test)]
fn outline_of(
    set: &OpSet,
    spine: Option<&OpSet>,
    stroke: &Stroke,
    origin: (f64, f64),
    camera: Camera,
    scale: f64,
) -> Outline {
    let painted = painted_ops(set, spine, stroke, origin, camera.zoom);
    let dash = walked_dash(set, stroke, painted, camera, scale);
    traced(set, stroke, painted, camera, scale, dash).outline()
}

/// How a traced set paints: a stroke of that width and dash, or a fill, even-odd or not.
#[derive(Clone, Copy)]
enum Look {
    Stroke(f32, Option<[f32; 2]>),
    Fill(bool),
}

/// A set's painted ops ready to trace relative to its anchor, in the style they paint.
struct Traced<'a> {
    drawn: &'a OpSet,
    step: f64,
    zoom: f64,
    scale: f64,
    look: Look,
}

impl Traced<'_> {
    fn trace(&self, sink: &mut impl Sink) {
        let filled = matches!(self.look, Look::Fill(_));
        let ops = counted(paint::thinned(self.drawn.ops(), self.step));
        trace_into(ops, filled, self.zoom, self.scale, sink);
    }

    /// Traces only the subpaths `keep` picks, in one pass over the set, and returns how many
    /// subpaths the set has. Each picked run after the first opens with a Move, which resets
    /// the trace, so it traces as it would alone.
    fn trace_where(&self, mut keep: impl FnMut(u32) -> bool, sink: &mut impl Sink) -> u32 {
        let filled = matches!(self.look, Look::Fill(_));
        let mut count = 0;
        let ops = paint::runs(counted(paint::thinned(self.drawn.ops(), self.step)))
            .filter(|&(i, _)| {
                count = i.saturating_add(1);
                keep(i)
            })
            .map(|(_, op)| op);
        trace_into(ops, filled, self.zoom, self.scale, sink);
        count
    }

    /// Traces the `kept` subpaths: from `starts` straight off each run's first op when given,
    /// else by the filtered walk over the whole set.
    fn trace_kept(&self, kept: &[u32], starts: Option<&[u32]>, sink: &mut impl Sink) {
        let Some(starts) = starts else {
            self.trace_where(|i| kept.binary_search(&i).is_ok(), sink);
            return;
        };
        let filled = matches!(self.look, Look::Fill(_));
        let ops = counted(paint::kept_runs(
            |s| self.drawn.ops_from(s),
            starts,
            self.step,
        ));
        trace_into(ops, filled, self.zoom, self.scale, sink);
    }

    /// The picked subpaths' segs, one list each in index order.
    fn runs_where(&self, keep: impl FnMut(u32) -> bool) -> Vec<Vec<Seg>> {
        let mut split = Split::default();
        self.trace_where(keep, &mut split);
        split.0
    }

    /// Fills `parts` for every kept subpath with no outline: strokes via `set_measured`
    /// (decided once into `parts.measured`, dashed sets only) and `stroke_part`; fills as the
    /// run's segs under the set's rule. Sizes `parts.outlines` to the subpath count.
    fn trace_parts(&self, kept: Option<&[u32]>, parts: &mut Parts) {
        let held = &parts.outlines;
        let mut picked: Vec<u32> = Vec::new();
        let mut split = Split::default();
        let count = self.trace_where(
            |i| {
                let want = kept.is_none_or(|k| k.binary_search(&i).is_ok())
                    && held.get(i as usize).is_none_or(Option::is_none);
                if want && picked.last() != Some(&i) {
                    picked.push(i);
                }
                want
            },
            &mut split,
        );
        let measured = match self.look {
            Look::Stroke(_, Some(dash)) => *parts.measured.get_or_insert_with(|| {
                let rest = || self.runs_where(|i| picked.binary_search(&i).is_err());
                set_measured(split.0.iter().map(Vec::as_slice), dash, rest) != Measured::Nowhere
            }),
            Look::Stroke(..) | Look::Fill(_) => false,
        };
        if parts.outlines.len() < count as usize {
            parts.outlines.resize(count as usize, None);
        }
        for (i, segs) in picked.iter().zip(split.0) {
            let outline = match self.look {
                Look::Stroke(width, dash) => stroke_part(&segs, width, dash, measured),
                Look::Fill(even_odd) => Outline::fill(segs, even_odd),
            };
            if let Some(slot) = parts.outlines.get_mut(*i as usize) {
                *slot = Some(outline);
            }
        }
    }

    /// The traced segs as the cache holds them: stroked once by tiny-skia, or filled.
    #[cfg(test)]
    fn outline(&self) -> Outline {
        // One seg per op covers a fill; a stroke's flattened cubics grow past it.
        let (low, high) = paint::thinned(self.drawn.ops(), self.step).size_hint();
        let mut segs = Vec::with_capacity(high.unwrap_or(low));
        self.trace(&mut segs);
        match self.look {
            Look::Stroke(width, dash) => Outline::stroke(&segs, width, dash),
            Look::Fill(even_odd) => Outline::fill(segs, even_odd),
        }
    }

    /// The traced segs placed at `offset` straight into a GPUI builder; None when a placed
    /// point is non-finite or the builder rejects them. With `kept`, only those subpaths are
    /// fed, none for an empty list; a dashed stroke feeds them dashed when a kept subpath is
    /// measured, nothing when only a culled one is, and undashed when none is. With `starts`,
    /// the kept runs are read from where each opens; a dashed set still walks its culled runs
    /// when no kept subpath is measured, which the pattern alone cannot decide.
    fn place(
        &self,
        offset: (f32, f32),
        kept: Option<&[u32]>,
        starts: Option<&[u32]>,
    ) -> Option<Path> {
        let Some(kept) = kept else {
            let mut placing = match self.look {
                Look::Stroke(width, dash) => Placing::stroke(width, dash, offset)?,
                Look::Fill(even_odd) => Placing::fill(even_odd, offset)?,
            };
            self.trace(&mut placing);
            return placing.finish();
        };
        if kept.is_empty() {
            return None;
        }
        let keep = |i: u32| kept.binary_search(&i).is_ok();
        let mut placing = match self.look {
            Look::Stroke(width, Some(dash)) => {
                // The dash depends on whether any subpath is measured, so the kept runs are
                // traced once to decide before any is fed.
                let mut split = Split::default();
                self.trace_kept(kept, starts, &mut split);
                let runs = split.0;
                let rest = || self.runs_where(|i| !keep(i));
                let dash = match set_measured(runs.iter().map(Vec::as_slice), dash, rest) {
                    Measured::Kept => Some(dash),
                    Measured::Other => return None,
                    Measured::Nowhere => None,
                };
                let mut placing = Placing::stroke(width, dash, offset)?;
                for s in runs.iter().flatten() {
                    if !placing.seg(*s) {
                        break;
                    }
                }
                return placing.finish();
            }
            Look::Stroke(width, None) => Placing::stroke(width, None, offset)?,
            Look::Fill(even_odd) => Placing::fill(even_odd, offset)?,
        };
        self.trace_kept(kept, starts, &mut placing);
        placing.finish()
    }
}

/// A trace split into one seg list per subpath: each Move after the first seg opens the next.
#[derive(Default)]
struct Split(Vec<Vec<Seg>>);

impl Sink for Split {
    fn seg(&mut self, s: Seg) -> bool {
        match self.0.last_mut() {
            Some(run) if !matches!(s, Seg::Move(..)) => run.push(s),
            _ => self.0.push(vec![s]),
        }
        true
    }
}

#[cfg(test)]
thread_local! {
    /// How many dash-length walks `walked_dash` has run on this thread.
    static DASH_WALKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many ops traces and dash-length walks have read on this thread.
    static OPS_READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many fill subpaths `shape` and `shape_parts` have walked on this thread.
    static FILL_WALKED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Counts `w`, a walk of `set`, into `FILL_WALKED` when `set` is fill lines.
#[cfg(test)]
fn count_fill(set: &OpSet, w: &paint::Walk) {
    if set.kind == SetKind::Sketch {
        FILL_WALKED.with(|n| n.set(n.get() + w.subpaths));
    }
}

/// `ops` as they are read, counted into `OPS_READ` under test.
fn counted(ops: impl Iterator<Item = Op>) -> impl Iterator<Item = Op> {
    #[cfg(test)]
    let ops = ops.inspect(|_| OPS_READ.with(|n| n.set(n.get() + 1)));
    ops
}

/// The `[on, off]` pattern `set` dashes with, given its `painted_ops`, from a fresh walk of
/// its whole length; only a dashed stroke walks. The price walk records the same pattern.
#[cfg(test)]
fn walked_dash(
    set: &OpSet,
    stroke: &Stroke,
    (drawn, at, painted): (&OpSet, (f64, f64), Paint),
    camera: Camera,
    scale: f64,
) -> Option<[f32; 2]> {
    let zoom = camera.zoom;
    let len = || {
        DASH_WALKS.with(|n| n.set(n.get() + 1));
        let ops = paint::thinned(drawn.ops(), thin_step_of(set, stroke, zoom, scale));
        paint::walk(counted(ops), at, camera, scale).len as f32
    };
    dash_of(painted, stroke, zoom, len)
}

/// What `path_of` and `cached_path` both paint for `set`, given its `painted_ops` and `dash`,
/// the whole set's pattern: thin ink its spine, thinned. Each contour restarts the dash, so a
/// kept subset dashes as in the whole set without walking it; `dash_array`'s period cap on the
/// whole length keeps every subset far under tiny-skia's own dash cap.
fn traced<'a>(
    set: &OpSet,
    stroke: &Stroke,
    (drawn, _, painted): (&'a OpSet, (f64, f64), Paint),
    camera: Camera,
    scale: f64,
    dash: Option<[f32; 2]>,
) -> Traced<'a> {
    let zoom = camera.zoom;
    // Thin ink drops spine points closer than a device step, priced the same way by `shape`.
    let step = thin_step_of(set, stroke, zoom, scale);
    let look = match painted {
        Paint::Stroke { width, .. } => Look::Stroke(width, dash),
        Paint::Fill { nonzero } => Look::Fill(!nonzero),
        _ => Look::Fill(true),
    };
    Traced {
        drawn,
        step,
        zoom,
        scale,
        look,
    }
}

/// The painted set's own origin on the canvas, in logical px, f64.
#[cfg(test)]
fn anchor_of(
    set: &OpSet,
    spine: Option<&OpSet>,
    stroke: &Stroke,
    origin: (f64, f64),
    camera: Camera,
) -> (f64, f64) {
    camera.to_screen(painted_ops(set, spine, stroke, origin, camera.zoom).1)
}

/// Where an outline anchored at `anchor` sits in the window: `corner + anchor`, summed in
/// f64, then f32.
fn offset_of(corner: (f32, f32), anchor: (f64, f64)) -> (f32, f32) {
    (
        (f64::from(corner.0) + anchor.0) as f32,
        (f64::from(corner.1) + anchor.1) as f32,
    )
}

/// A stroke builder `width` px wide, the gpui route `Outline::stroke` reproduces. Strokes
/// join with bevels and arrive as lines; caps round once `round_caps(width)` holds.
#[cfg(test)]
fn stroked(width: f32) -> PathBuilder {
    let line_cap = if round_caps(width) {
        LineCap::Round
    } else {
        LineCap::Butt
    };
    PathBuilder::fill().with_style(PathStyle::Stroke(StrokeOptions {
        line_width: width,
        line_join: LineJoin::Bevel,
        line_cap,
        ..StrokeOptions::default()
    }))
}

/// `ops` in logical px relative to their set's own origin: each point is its local offset
/// times `zoom`, the same at every pan. A fill keeps its cubics; a stroke gets each cubic
/// flattened into `paint::cubic_lines(last, ctrl, zoom, scale)` lines, since tiny-skia's curve
/// offsetting has no bound on the curves it makes while a line's offset and bevel are five.
fn trace_into(
    ops: impl IntoIterator<Item = Op>,
    filled: bool,
    zoom: f64,
    scale: f64,
    sink: &mut impl Sink,
) {
    let rel = |x: f64, y: f64| ((x * zoom) as f32, (y * zoom) as f32);
    // The local point beside its relative one: a cubic's line count is measured from it, as
    // `walk` counts, so the outline paints as many lines as the budget priced.
    let mut current = (0.0_f32, 0.0_f32);
    let mut last = (0.0, 0.0);
    // Each seg goes to the sink as it is made; the sink stops the trace by returning false.
    let mut send = |s| sink.seg(s);
    for op in ops {
        match op {
            Op::Move(x, y) => {
                current = rel(x, y);
                last = (x, y);
                if !send(Seg::Move(current.0, current.1)) {
                    return;
                }
            }
            Op::Line(x, y) => {
                current = rel(x, y);
                last = (x, y);
                if !send(Seg::Line(current.0, current.1)) {
                    return;
                }
            }
            Op::Cubic([ax, ay, bx, by, x, y]) => {
                let p = [current, rel(ax, ay), rel(bx, by), rel(x, y)];
                if filled {
                    if !send(Seg::Cubic([p[1].0, p[1].1, p[2].0, p[2].1, p[3].0, p[3].1])) {
                        return;
                    }
                } else {
                    let n = paint::cubic_lines(last, [(ax, ay), (bx, by), (x, y)], zoom, scale);
                    for i in 1..n {
                        let (lx, ly) = cubic_at(p, f64::from(i) / f64::from(n));
                        if !send(Seg::Line(lx, ly)) {
                            return;
                        }
                    }
                    if !send(Seg::Line(p[3].0, p[3].1)) {
                        return;
                    }
                }
                current = p[3];
                last = (x, y);
            }
            _ => {}
        }
    }
}

/// `ops` traced as `trace_into` traces them, collected.
#[cfg(test)]
fn trace(ops: impl IntoIterator<Item = Op>, filled: bool, zoom: f64, scale: f64) -> Vec<Seg> {
    let mut segs = Vec::new();
    trace_into(ops, filled, zoom, scale, &mut segs);
    segs
}

/// The point at `t` along the cubic with control points `p`.
fn cubic_at(p: [(f32, f32); 4], t: f64) -> (f32, f32) {
    let u = 1.0 - t;
    let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
    let axis = |f: fn((f32, f32)) -> f32| -> f32 {
        p.iter()
            .zip(w)
            .map(|(q, k)| f64::from(f(*q)) * k)
            .sum::<f64>() as f32
    };
    (axis(|q| q.0), axis(|q| q.1))
}

/// Shapes each label line in the label's face at its raster size and lays it out at its exact
/// screen size, aligned within the label's laid-out width. A label too small to read adds
/// nothing, and nor does a line of blanks, whose row stays empty.
#[expect(
    clippy::too_many_arguments,
    reason = "one call site threading the frame's state"
)]
fn label_lines(
    draws: &mut Vec<Draw>,
    label: &Label,
    align: TextAlign,
    stroke: &Stroke,
    origin: (f64, f64),
    view: View,
    corner: (f32, f32),
    window: &mut Window,
) {
    let camera = view.camera;
    let Some(size_px) = label_px(label.world_size, camera.zoom) else {
        return;
    };
    let colour = Hsla::from(paint::rgba(stroke.colour.shown(view.appearance)));
    let line_height = size_px * LINE_HEIGHT_EM;
    let (x, y) = paint::to_px(label.at, origin, camera);
    // Glyphs raster at a bounded set of sizes at or below the exact one; their shaped
    // positions scale up so the line spans exactly what was measured.
    let raster = glyphs::raster_px(size_px, view.scale, view.moving);
    let mut marks = Vec::with_capacity(label.lines.len());
    let laid: Vec<Row> = label
        .lines
        .iter()
        .zip(glyphs::frames(&label.lines))
        .enumerate()
        .filter(|(_, (line, _))| !line.text.chars().all(is_blank))
        .map(|(row, (line, frame))| {
            let runs = label_runs(line, colour, view.tags, view.faces.face(label.family));
            let layout = glyphs::shape_row(line, frame, &runs, size_px, |text, runs| {
                let shaped = window
                    .text_system()
                    .shape_line(text, px(raster), runs, None);
                Arc::clone(&shaped)
            });
            // The budget priced one slot per marked char, so that is the most spans to draw.
            let cap = line
                .lookalike
                .iter()
                .filter_map(|r| line.text.get(r.clone()))
                .map(|s| s.chars().count())
                .sum();
            marks.push(mark_spans(&layout, &line.text, &line.lookalike, cap));
            Row {
                row,
                layout,
                decorations: glyphs::decorations(&runs),
            }
        })
        .collect();
    let top_left = point(px(corner.0 + x), px(corner.1 + y));
    // A fallback font may paint a line wider or narrower than the scene measured it, so the lines
    // align within the block as laid out, which is what sits on the shape's centre.
    let within = px((f64::from(label.width()) * camera.zoom) as f32);
    let placed = place(laid, within, top_left, px(line_height), align);
    let mark = UnderlineStyle {
        thickness: px(mark_thickness(size_px)),
        color: Some(view.tags.fg),
        wavy: true,
    };
    draws.extend(placed.into_iter().zip(marks).map(|(line, marks)| {
        Draw::Text(Box::new(TextLine {
            marks,
            mark,
            ..line
        }))
    }));
}

/// The visual spans `(x, width)` from the line's origin under the glyphs whose source byte
/// `index` in `text` lies in one of `ranges`, in whatever order the glyphs arrive. A glyph
/// reaches from its x to the next greater x, the last to `layout.width`; glyphs sharing an x
/// are marked only if all are, and the bidi marks U+061C, U+200E and U+200F are passed over.
/// Touching marked stretches are one span. At most `cap` spans, the leftmost first; a span of
/// no width is left out.
fn mark_spans(
    layout: &LineLayout,
    text: &str,
    ranges: &[Range<usize>],
    cap: usize,
) -> Vec<(Pixels, Pixels)> {
    let mut spans = Vec::new();
    if ranges.is_empty() {
        return spans;
    }
    // A direction mark has no advance and is never in a range, so left in it would share the
    // x of the letter beside it and unmark that letter.
    let bidi_mark = |index: usize| {
        let at = text.get(index..).and_then(|rest| rest.chars().next());
        matches!(at, Some('\u{061C}' | '\u{200E}' | '\u{200F}'))
    };
    // Order the glyphs by their left edge: a right-to-left line hands them over from the right
    // edge leftwards, and only their place on the line says what each one reaches to.
    let mut glyphs: Vec<(Pixels, bool)> = layout
        .runs
        .iter()
        .flat_map(|run| run.glyphs.iter())
        .filter(|g| !bidi_mark(g.index))
        .map(|g| (g.position.x, ranges.iter().any(|r| r.contains(&g.index))))
        .collect();
    glyphs.sort_by(|a, b| f32::from(a.0).total_cmp(&f32::from(b.0)));
    // Glyphs stacked on one x become a single stop, so a marked glyph of no advance cannot
    // claim the box of an unmarked one.
    let mut stops: Vec<(Pixels, bool)> = Vec::with_capacity(glyphs.len());
    for (x, marked) in glyphs {
        match stops.last_mut() {
            Some(last) if last.0 == x => last.1 &= marked,
            _ => stops.push((x, marked)),
        }
    }
    // With the line's end as a closing sentinel, a marked stop opens a span and the next
    // unmarked one closes it.
    let mut open = None;
    for (x, marked) in stops.into_iter().chain([(layout.width, false)]) {
        match (open, marked) {
            (None, true) => open = Some(x),
            (Some(start), false) => {
                if x > start {
                    spans.push((start, x - start));
                }
                open = None;
            }
            _ => {}
        }
    }
    spans.truncate(cap);
    spans
}

/// The wave's stroke for a label `size_px` tall: `(size_px / 14.0).clamp(1.0, 2.5)`.
fn mark_thickness(size_px: f32) -> f32 {
    (size_px / 14.0).clamp(1.0, 2.5)
}

/// A label line as shaped, and the row of its block it is painted in.
struct Row {
    row: usize,
    layout: LineLayout,
    decorations: Vec<DecorationRun>,
}

/// Puts each of `laid` in its row, rows `line_height` apart from `top_left`, starting where
/// `align` puts it in a block `within` wide, with no marks yet.
fn place(
    laid: Vec<Row>,
    within: Pixels,
    top_left: Point<Pixels>,
    line_height: Pixels,
    align: TextAlign,
) -> Vec<TextLine> {
    laid.into_iter()
        .map(|line| {
            let x = aligned_x(top_left.x, align, within, line.layout.width);
            TextLine {
                origin: point(x, top_left.y + line_height * line.row as f32),
                layout: line.layout,
                decorations: line.decorations,
                line_height,
                marks: Vec::new(),
                mark: UnderlineStyle::default(),
            }
        })
        .collect()
}

/// Where a line `line_width` wide starts when `align`ed within `width` from `origin_x`; the
/// same arithmetic as gpui's own alignment, so glyphs land bit-identically.
fn aligned_x(origin_x: Pixels, align: TextAlign, width: Pixels, line_width: Pixels) -> Pixels {
    match align {
        TextAlign::Left => origin_x,
        TextAlign::Center => (origin_x * 2.0 + width - line_width) / 2.0,
        TextAlign::Right => origin_x + width - line_width,
    }
}

/// One run per stretch of `line.text`, all in `face`: shown text in `ink` with no background,
/// each tag in `tags.fg` on `tags.bg`; lengths are bytes and sum to `line.text.len()`; an empty
/// line is one zero-length run.
fn label_runs(line: &LabelLine, ink: Hsla, tags: TagColours, face: &'static str) -> Vec<TextRun> {
    let run = |len, color, background_color| TextRun {
        len,
        font: font(face),
        color,
        background_color,
        underline: None,
        strikethrough: None,
    };
    // Walk the tag ranges in order, emitting the shown gap before each tag and the tail after
    // the last; an empty line still needs one run for gpui to shape it.
    let mut runs = Vec::with_capacity(2 * line.hidden.len() + 1);
    let mut at = 0;
    for tag in &line.hidden {
        if tag.start > at {
            runs.push(run(tag.start - at, ink, None));
        }
        runs.push(run(tag.len(), tags.fg, Some(tags.bg)));
        at = tag.end;
    }
    if at < line.text.len() || runs.is_empty() {
        runs.push(run(line.text.len() - at, ink, None));
    }
    runs
}

fn text_align(align: Align) -> TextAlign {
    match align {
        Align::Center => TextAlign::Center,
        Align::Right => TextAlign::Right,
        Align::Left | _ => TextAlign::Left,
    }
}

fn rect_of(b: Bounds<Pixels>) -> Rect {
    let (x, y) = (
        f64::from(f32::from(b.origin.x)),
        f64::from(f32::from(b.origin.y)),
    );
    Rect::new(
        x,
        y,
        x + f64::from(f32::from(b.size.width)),
        y + f64::from(f32::from(b.size.height)),
    )
}

#[cfg(test)]
#[allow(dead_code, clippy::unwrap_used, clippy::panic)]
#[path = "../../../placemat-core/tests/board/util.rs"]
mod board_util;

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use gpui_kit::{Background, PaintedPath, PathPaint, PathTile};
    use placemat_core::board::Colour;
    use placemat_core::board::{FillStyle, read_file};
    use placemat_core::edit::Selection;
    use placemat_core::scene::FixedAdvance;
    use placemat_core::scene::Framing;
    use placemat_core::scene::{HAIRLINE_PX, LabelLine, ink_thin};

    use super::board_util::{
        all_kinds_board, cross_hatched_boxes, extremes_board, hachured_box, limits_board,
        stacked_hachure_board, stacked_hachure_boxes,
    };
    use super::*;
    use crate::theme::THEME_JSON;
    use crate::viewer::budget::{
        FILL_SUBPATHS_MAX, GLYPHS_MAX, PATH_BYTES_MAX, SHADE_MAX, SHADE_SLOT_CUT_MAX,
        SHADE_SOLO_MAX, SHARE_BYTES_MAX, allocate, allocate_within, path_cost_near,
    };
    use crate::viewer::measure::{HAND_FACE, PLAIN_FACE};
    use crate::viewer::prices::{L1_EPS, Record};

    mod bench_drag;
    mod bench_pan;
    mod canvas;
    mod done;
    mod frames;
    mod hatch_cut;
    mod labels;
    mod pan;
    mod preview;
    mod replay;
    mod share;
    mod slot;
    mod slot_price;
    mod stage;

    /// `super::plan` for a full scene, which leaves the fill store alone.
    fn plan<'a>(
        scene: &'a Scene,
        board: &Board,
        view: View,
        drag: Option<((f64, f64), &'a Selection)>,
        hidden: &BTreeSet<placemat_core::board::ElementId>,
        prices: &mut PriceCache,
    ) -> Vec<Planned<'a>> {
        let mut cuts = CutStore::default();
        plan_cut(scene, board, view, drag, hidden, prices, &mut cuts)
    }

    /// `plan` leaving what it cut in `cuts`.
    fn plan_cut<'a>(
        scene: &'a Scene,
        board: &Board,
        view: View,
        drag: Option<((f64, f64), &'a Selection)>,
        hidden: &BTreeSet<placemat_core::board::ElementId>,
        prices: &mut PriceCache,
        cuts: &mut CutStore,
    ) -> Vec<Planned<'a>> {
        let mut fills = FillStore::default();
        let planned = super::plan(
            scene,
            board,
            view,
            drag,
            hidden,
            &mut Previews::default(),
            prices,
            &mut fills,
            cuts,
        );
        assert_eq!(
            fills.built(),
            (0, 0),
            "a full scene leaves no fill to build"
        );
        planned
    }

    /// The paths `e` paints while it is drawn over an empty board, whose store stays empty.
    fn preview_draws(e: &BoardItem, draft: &Draft, view: View) -> Vec<Draw> {
        let board = Board::new();
        let scene = Scene::outline(&board, &MEASURE);
        let drawn = (e.clone(), Arc::new(draft.clone()));
        let mut previews = Previews::of(&scene, &board, &[], Some(&drawn));
        let (mut prices, mut cuts) = (PriceCache::default(), CutStore::default());
        let mut fills = FillStore::default();
        let planned = super::plan(
            &scene,
            &board,
            view,
            None,
            &BTreeSet::new(),
            &mut previews,
            &mut prices,
            &mut fills,
            &mut cuts,
        );
        let [p] = planned.as_slice() else {
            panic!("one preview, not {}", planned.len());
        };
        let (fill, mut held) = (fill_of(&e.kind), OutlineCache::default());
        let cuts = &mut previews.cuts;
        let paths = p.sets().enumerate().filter_map(|(index, set)| {
            let colour = ink(set.kind, &e.stroke, fill, view.appearance)?;
            let at = (0.0, 0.0);
            let path = set_path(&mut held, cuts, p, prices.culls(), index, set, e, view, at)?;
            Some(Draw::Path(path, colour))
        });
        paths.collect()
    }

    const VIEWPORT: (f64, f64) = (1280.0, 800.0);
    const SCALE: f64 = 2.0;
    const MEASURE: FixedAdvance = FixedAdvance::new(0.6, LINE_HEIGHT_EM);

    /// The dash pattern `path_of` builds `set` with and `shape` prices it at.
    fn drawn_dash(
        set: &OpSet,
        spine: Option<&OpSet>,
        stroke: &Stroke,
        origin: (f64, f64),
        view: View,
    ) -> Option<[f32; 2]> {
        let (drawn, at, painted) = painted_ops(set, spine, stroke, origin, view.camera.zoom);
        let step = thin_step_of(set, stroke, view.camera.zoom, view.scale);
        let ops = || paint::thinned(drawn.ops(), step);
        dash_of(painted, stroke, view.camera.zoom, || {
            paint::walk(ops(), at, view.camera, view.scale).len as f32
        })
    }

    fn fitted(scene: &Scene) -> View {
        let camera = Framing::default().camera_for(scene.bounds(), VIEWPORT);
        View {
            camera,
            viewport: VIEWPORT,
            scale: SCALE,
            tags: TagColours::default(),
            appearance: Appearance::Light,
            faces: Faces::default(),
            moving: false,
        }
    }

    fn at_max_zoom(scene: &Scene) -> View {
        let mut view = fitted(scene);
        let factor = Camera::MAX_ZOOM / view.camera.zoom;
        view.camera
            .zoom_about((VIEWPORT.0 / 2.0, VIEWPORT.1 / 2.0), factor);
        view
    }

    /// Zoom 30 centred on the first element's top-left corner, so its outline and fill both
    /// cross the view; a sparse board's own centre can fall between elements.
    fn on_first_element(scene: &Scene) -> View {
        let mut view = fitted(scene);
        let corner = scene
            .visible(view.camera.view(VIEWPORT))
            .next()
            .map(|v| (v.bounds.x0, v.bounds.y0))
            .unwrap();
        let half = (VIEWPORT.0 / 2.0, VIEWPORT.1 / 2.0);
        view.camera = Camera::new(
            (
                corner.0 - half.0 / Camera::MAX_ZOOM,
                corner.1 - half.1 / Camera::MAX_ZOOM,
            ),
            Camera::MAX_ZOOM,
        );
        view
    }

    fn granted_bytes(p: &Planned<'_>) -> u64 {
        match p.grant.detail {
            Detail::Full => p.cost.full,
            Detail::Simple => p.cost.simple,
            Detail::Dot | _ => 0,
        }
    }

    fn granted_shade(p: &Planned<'_>) -> u64 {
        match p.grant.detail {
            Detail::Full => p.cost.full_shade,
            Detail::Simple => p.cost.simple_shade,
            Detail::Dot | _ => 0,
        }
    }

    /// `planned` re-granted by the glyph and byte pools alone, so the byte-pool checks keep
    /// measuring the byte price whatever the shade pool cuts. A skipped fill has no
    /// byte price, so its item is offered what the frame offered it.
    fn byte_only(mut planned: Vec<Planned<'_>>) -> Vec<Planned<'_>> {
        let costs: Vec<Cost> = planned.iter().map(Planned::offered).collect();
        let grants = allocate_within(&costs, GLYPHS_MAX, PATH_BYTES_MAX, u64::MAX);
        for (p, g) in planned.iter_mut().zip(grants) {
            p.grant = g;
        }
        planned
    }

    #[test]
    fn records_are_walked_only_for_sets_that_cross_the_clip_once_per_key() {
        // At fit every set lies inside the clip, so none walks its records.
        for (name, board) in [
            ("grid-1000", grid("grid-1000.board")),
            ("limits", limits_board()),
        ] {
            let scene = Scene::build(&board, &MEASURE);
            let mut prices = PriceCache::default();
            plan(
                &scene,
                &board,
                fitted(&scene),
                None,
                &BTreeSet::new(),
                &mut prices,
            );
            assert_eq!(prices.records(), 0, "{name} at fit walks no records");
            assert_eq!(prices.walked(), 0, "{name} at fit walks no records");
        }
        let board = extremes_board();
        let scene = Scene::build(&board, &MEASURE);
        let view = at_max_zoom(&scene);
        let mut prices = PriceCache::default();
        plan(&scene, &board, view, None, &BTreeSet::new(), &mut prices);
        let (records, walked) = (prices.records(), prices.walked());
        assert!(
            records > 0,
            "extremes at zoom 30 holds the crossing sets' records"
        );
        assert_eq!(walked, 0, "each crossing set walked once, at fill");
        plan(&scene, &board, view, None, &BTreeSet::new(), &mut prices);
        assert_eq!(
            (prices.records(), prices.walked()),
            (records, walked),
            "the same key walks none again"
        );
    }

    #[test]
    fn every_set_box_lies_within_its_item_reach() {
        let boards = [
            ("grid-1000", grid("grid-1000.board")),
            ("limits", limits_board()),
            ("extremes", extremes_board()),
            ("stacked", three_of(&stacked_hachure_board())),
        ];
        // A drag moves every item's bounds and origin by one world offset; the reach must follow.
        let offsets = [(0.0, 0.0), (0.375, -0.625), (37.25, -21.5)];
        let mut dragged = 0;
        for (name, board) in &boards {
            let scene = Scene::build(board, &MEASURE);
            for at in [FIT, ZOOM, ZOOM_ON_ELEMENT] {
                let view = (at.1)(&scene);
                for offset in offsets {
                    let moved =
                        scene.visible_moved(view.camera.view(view.viewport), offset, |_| true);
                    for v in moved {
                        let e = board.get(v.id).unwrap();
                        let reach = item_reach(&v, view);
                        for set in v.geometry.rough.iter().chain(&v.geometry.outline) {
                            let b =
                                shape(set, v.geometry.spine.as_ref(), &e.stroke, v.origin, view)
                                    .bounds;
                            if ![b.x0, b.y0, b.x1, b.y1].iter().all(|c| c.is_finite()) {
                                continue;
                            }
                            dragged += usize::from(offset != (0.0, 0.0));
                            assert!(
                                b.x0 >= reach.x0
                                    && b.y0 >= reach.y0
                                    && b.x1 <= reach.x1
                                    && b.y1 <= reach.y1,
                                "{name} {} {} at {offset:?}: set box {b:?} outside item reach {reach:?}",
                                at.0,
                                v.id
                            );
                        }
                    }
                }
            }
        }
        assert!(dragged > 0, "some dragged set was checked");
    }

    #[test]
    fn a_set_crossing_at_fill_takes_one_walk_and_its_entry_is_shapes_bit_for_bit() {
        let board = extremes_board();
        let scene = Scene::build(&board, &MEASURE);
        let view = at_max_zoom(&scene);
        let clip = clip_of(view);
        let mut prices = PriceCache::default();
        // The fills the frame skipped are priced too, so their entries are compared as well.
        for p in plan(&scene, &board, view, None, &BTreeSet::new(), &mut prices) {
            price_whole(&p, &board, view, &mut prices);
        }
        assert_eq!(prices.walked(), 0, "every crossing set walked at fill");
        let (mut compared, mut crossing) = (0, 0);
        for v in scene.visible(view.camera.view(view.viewport)) {
            let e = board.get(v.id).unwrap();
            let spine = v.geometry.spine.as_ref();
            let (sx, sy) = view.camera.to_screen(v.origin);
            let anchor = (sx * view.scale, sy * view.scale);
            for list in [List::Fill, List::Rough, List::Outline] {
                let sets = list_sets(v.geometry, list);
                // A list the plan never priced fills empty here and is skipped.
                let held = prices.list(v.rank, list, |_| {}).to_vec();
                assert!(
                    held.is_empty() || held.len() == sets.len(),
                    "{} {list:?}",
                    v.id
                );
                for (got, set) in held.iter().zip(sets) {
                    let sh = shape(set, spine, &e.stroke, v.origin, view);
                    let want = Entry::new(sh.curves, sh.bounds, sh.l1, anchor).with_dash(sh.dash);
                    assert_eq!(
                        got.bits(),
                        want.bits(),
                        "{} {list:?}: the fused entry is shape's",
                        v.id
                    );
                    compared += 1;
                    crossing += usize::from(crosses(sh.bounds, clip));
                }
            }
        }
        assert!(
            compared > 0 && crossing > 0,
            "the board has crossing sets to compare"
        );
    }

    #[test]
    fn a_set_that_crosses_only_after_a_pan_still_walks_lazily_once() {
        let board = limits_board();
        let scene = Scene::build(&board, &MEASURE);
        let mut view = fitted(&scene);
        let mut prices = PriceCache::default();
        plan(&scene, &board, view, None, &BTreeSet::new(), &mut prices);
        assert_eq!(
            (prices.records(), prices.walked()),
            (0, 0),
            "limits at fit crosses nowhere"
        );
        view.camera.pan(VIEWPORT.0 / 2.0, 0.0);
        plan(&scene, &board, view, None, &BTreeSet::new(), &mut prices);
        let walked = prices.walked();
        assert!(
            walked > 0,
            "the pan brings held sets across the right edge; they walk lazily"
        );
        plan(&scene, &board, view, None, &BTreeSet::new(), &mut prices);
        assert_eq!(prices.walked(), walked, "the same key walks none again");
    }

    fn grid(name: &str) -> Board {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../placemat-core/tests/fixtures/boards/perf")
            .join(name);
        read_file(&path).unwrap().board
    }

    fn heads_board() -> Board {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../placemat-core/tests/fixtures/boards/canonical/heads.board");
        read_file(&path).unwrap().board
    }

    /// The dashed arrow's Solid head sets beside copies relabelled Fill, with the arrow's
    /// stroke, origin and the fitted view.
    struct Solids {
        pairs: Vec<(OpSet, OpSet)>,
        stroke: Stroke,
        origin: (f64, f64),
        view: View,
    }

    fn dashed_solids() -> Solids {
        let board = heads_board();
        let scene = Scene::build(&board, &MEASURE);
        let view = fitted(&scene);
        let v = scene
            .visible(scene.bounds().unwrap())
            .find(|v| v.id.as_str() == "dashed")
            .unwrap();
        let pairs: Vec<(OpSet, OpSet)> = v
            .geometry
            .rough
            .iter()
            .filter(|s| s.kind == SetKind::Solid)
            .map(|s| {
                let mut fill = s.clone();
                fill.kind = SetKind::Fill;
                (s.clone(), fill)
            })
            .collect();
        assert_eq!(pairs.len(), 2, "a triangle and a dot head");
        Solids {
            pairs,
            stroke: board.get(v.id).unwrap().stroke,
            origin: v.origin,
            view,
        }
    }

    fn freedraw_board() -> Board {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../placemat-core/tests/fixtures/boards/canonical/freedraw.board");
        read_file(&path).unwrap().board
    }

    /// The cache's route for `set`: its outline built at `offset_of(corner, anchor_of(..))`.
    fn placed_path(
        set: &OpSet,
        spine: Option<&OpSet>,
        stroke: &Stroke,
        origin: (f64, f64),
        camera: Camera,
        corner: (f32, f32),
        scale: f64,
    ) -> Option<Path> {
        let anchor = anchor_of(set, spine, stroke, origin, camera);
        outline_of(set, spine, stroke, origin, camera, scale).build(offset_of(corner, anchor))
    }

    /// Sixty 1000 px rows: the whole set passes DASHES_MAX periods of the dash, each row alone stays under.
    fn long_rows(kind: SetKind) -> OpSet {
        let ops = (0..60_u32).flat_map(|i| {
            let y = 10.0 * f64::from(i);
            [Op::Move(0.0, y), Op::Line(1000.0, y)]
        });
        OpSet::new(kind, ops.collect())
    }

    #[test]
    fn a_set_past_the_dash_cap_paints_undashed_on_both_routes() {
        let stroke = caps_board(30, "dashed").elements().next().unwrap().stroke;
        let camera = Camera::new((-10.0, -10.0), 1.0);
        let width = stroke_px(stroke.width, 1.0);
        assert!(
            dash_array(stroke.dash, width, 60_000.0).is_none(),
            "the whole set trips the cap"
        );
        assert!(
            dash_array(stroke.dash, width, 1000.0).is_some(),
            "one row alone would dash"
        );
        let (dashed, plain) = (long_rows(SetKind::Stroke), long_rows(SetKind::Undashed));
        let direct = |s: &OpSet| {
            format!(
                "{:?}",
                path_of(s, None, &stroke, (0.0, 0.0), camera, (0.0, 0.0), SCALE)
            )
        };
        let held = |s: &OpSet| {
            format!(
                "{:?}",
                placed_path(s, None, &stroke, (0.0, 0.0), camera, (0.0, 0.0), SCALE)
            )
        };
        assert_eq!(direct(&dashed), direct(&plain), "direct");
        assert_eq!(held(&dashed), held(&plain), "held");
    }

    /// The held route for `set` with `kept`: its parts traced and built as the cache builds them.
    #[expect(clippy::too_many_arguments, reason = "mirrors path_kept")]
    fn placed_parts(
        set: &OpSet,
        spine: Option<&OpSet>,
        stroke: &Stroke,
        origin: (f64, f64),
        camera: Camera,
        corner: (f32, f32),
        scale: f64,
        kept: Option<&[u32]>,
    ) -> Option<Path> {
        let painted = painted_ops(set, spine, stroke, origin, camera.zoom);
        let offset = offset_of(corner, camera.to_screen(painted.1));
        // As `place`, an empty kept list paints no path.
        if kept.is_some_and(<[u32]>::is_empty) {
            return None;
        }
        let mut parts = Parts::default();
        let dash = walked_dash(set, stroke, painted, camera, scale);
        traced(set, stroke, painted, camera, scale, dash).trace_parts(kept, &mut parts);
        let all: Vec<u32> = (0..parts.outlines.len() as u32).collect();
        let refs: Vec<&Outline> = kept
            .unwrap_or(&all)
            .iter()
            .filter_map(|&i| parts.outlines.get(i as usize)?.as_ref())
            .collect();
        Outline::build_all(refs.iter().copied(), offset)
    }

    /// `set`'s dash pattern from a fresh walk of the whole set, as `path_of` decides it.
    fn dash_at(
        set: &OpSet,
        spine: Option<&OpSet>,
        stroke: &Stroke,
        origin: (f64, f64),
        camera: Camera,
        scale: f64,
    ) -> Option<[f32; 2]> {
        let painted = painted_ops(set, spine, stroke, origin, camera.zoom);
        walked_dash(set, stroke, painted, camera, scale)
    }

    #[test]
    fn a_culled_set_past_the_dash_cap_still_paints_undashed() {
        let stroke = caps_board(30, "dashed").elements().next().unwrap().stroke;
        let camera = Camera::new((-10.0, -10.0), 1.0);
        let kept: &[u32] = &[3, 4, 5];
        let (dashed, plain) = (long_rows(SetKind::Stroke), long_rows(SetKind::Undashed));
        let o = (0.0, 0.0);
        let direct = |s: &OpSet| {
            format!(
                "{:?}",
                path_kept(
                    s,
                    None,
                    &stroke,
                    o,
                    camera,
                    o_f32(),
                    SCALE,
                    Some(kept),
                    None,
                    dash_at(s, None, &stroke, o, camera, SCALE)
                )
            )
        };
        let held = |s: &OpSet| {
            format!(
                "{:?}",
                placed_parts(s, None, &stroke, o, camera, o_f32(), SCALE, Some(kept))
            )
        };
        assert_eq!(direct(&dashed), direct(&plain), "direct");
        assert_eq!(held(&dashed), held(&plain), "held");
    }

    #[test]
    fn a_kept_run_of_a_dashed_set_reads_only_its_own_ops() {
        let stroke = caps_board(30, "dashed").elements().next().unwrap().stroke;
        let camera = Camera::new((-10.0, -10.0), 1.0);
        // Five runs of three ops each, so the middle one opens at op 6.
        let ops: Vec<Op> = (0..5)
            .flat_map(|i| {
                let y = f64::from(i) * 20.0;
                [
                    Op::Move(0.0, y),
                    Op::Line(100.0, y),
                    Op::Line(100.0, y + 10.0),
                ]
            })
            .collect();
        let set = OpSet::new(SetKind::Stroke, ops);
        let o = (0.0, 0.0);
        let reads = || OPS_READ.with(std::cell::Cell::get);
        let dash = dash_at(&set, None, &stroke, o, camera, SCALE);
        assert!(dash.is_some(), "the set strokes dashed");
        let before = reads();
        let path = path_kept(
            &set,
            None,
            &stroke,
            o,
            camera,
            o_f32(),
            SCALE,
            Some(&[2]),
            Some(&[6]),
            dash,
        );
        assert!(
            path.is_some_and(|p| curve_count(&p) > 0),
            "the kept run paints"
        );
        assert_eq!(
            reads() - before,
            3,
            "ops read beyond the kept run's own three"
        );
    }

    #[test]
    fn the_priced_dash_is_the_fresh_walks_and_each_kept_subpath_paints_as_in_the_whole_set() {
        let mut checked = 0;
        for style in ["dashed", "dotted"] {
            let board = caps_board(30, style);
            let scene = Scene::build(&board, &MEASURE);
            let view = fitted(&scene);
            let (camera, scale, corner) = (view.camera, view.scale, (8.0, 40.0));
            let mut prices = PriceCache::default();
            // The first plan walks every set; the second reads each pattern back from its entry.
            plan(&scene, &board, view, None, &BTreeSet::new(), &mut prices);
            let planned = plan(&scene, &board, view, None, &BTreeSet::new(), &mut prices);
            for p in &planned {
                let e = board.get(p.v.id).unwrap();
                let (spine, origin) = (p.v.geometry.spine.as_ref(), p.v.origin);
                for (i, set) in p.sets().enumerate() {
                    let fresh = dash_at(set, spine, &e.stroke, origin, camera, scale);
                    let bits = |d: Option<[f32; 2]>| d.map(|d| d.map(f32::to_bits));
                    assert_eq!(
                        bits(p.dash(i)),
                        bits(fresh),
                        "{style} {} {:?}",
                        p.v.id,
                        set.kind
                    );
                    let (mut parts, mut starts) = (Vec::new(), Vec::new());
                    shape_parts(set, spine, &e.stroke, origin, view, &mut parts, &mut starts);
                    for (j, &start) in (0_u32..).zip(&starts) {
                        let at = (set, spine, &e.stroke, origin, camera, corner, scale);
                        let kept = [j];
                        let cached = path_kept(
                            at.0,
                            at.1,
                            at.2,
                            at.3,
                            at.4,
                            at.5,
                            at.6,
                            Some(&kept),
                            Some(&[start]),
                            p.dash(i),
                        );
                        let whole = path_kept(
                            at.0,
                            at.1,
                            at.2,
                            at.3,
                            at.4,
                            at.5,
                            at.6,
                            Some(&kept),
                            None,
                            fresh,
                        );
                        assert_eq!(
                            format!("{cached:?}"),
                            format!("{whole:?}"),
                            "{style} {} {:?} subpath {j}",
                            p.v.id,
                            set.kind
                        );
                        checked += usize::from(fresh.is_some());
                    }
                }
            }
        }
        assert!(checked > 0, "no dashed subpath was checked");
    }

    fn o_f32() -> (f32, f32) {
        (0.0, 0.0)
    }

    #[test]
    fn a_kept_zero_length_subpath_of_a_dashed_set_paints_nothing_on_either_route() {
        let stroke = caps_board(30, "dashed").elements().next().unwrap().stroke;
        let camera = Camera::new((-10.0, -10.0), 1.0);
        assert!(
            round_caps(stroke_px(stroke.width + 5, 1.0)),
            "drawn wide enough for round caps"
        );
        let ops = vec![
            Op::Move(0.0, 0.0),
            Op::Line(200.0, 0.0),
            Op::Move(50.0, 50.0),
            Op::Line(50.0, 50.0),
            Op::Move(0.0, 100.0),
            Op::Line(200.0, 100.0),
        ];
        let set = OpSet::new(SetKind::Stroke, ops);
        let o = (0.0, 0.0);
        let direct = |k: &[u32]| {
            path_kept(
                &set,
                None,
                &stroke,
                o,
                camera,
                o_f32(),
                SCALE,
                Some(k),
                None,
                dash_at(&set, None, &stroke, o, camera, SCALE),
            )
        };
        let held =
            |k: &[u32]| placed_parts(&set, None, &stroke, o, camera, o_f32(), SCALE, Some(k));
        let nothing = |p: Option<Path>| p.is_none_or(|p| curve_count(&p) == 0);
        assert!(
            nothing(direct(&[1])),
            "direct: a culled subpath is measured, so no dot"
        );
        assert!(nothing(held(&[1])), "held: likewise");
        assert_eq!(
            format!("{:?}", direct(&[0, 1])),
            format!("{:?}", direct(&[0])),
            "direct: it adds nothing mixed in"
        );
        assert_eq!(
            format!("{:?}", held(&[0, 1])),
            format!("{:?}", held(&[0])),
            "held: likewise"
        );
    }

    #[test]
    fn an_empty_kept_list_paints_nothing_without_walking_a_dashed_set() {
        let board = caps_board(20, "dotted");
        let scene = Scene::build(&board, &MEASURE);
        let view = fitted(&scene);
        let (camera, scale, corner) = (view.camera, view.scale, (8.0, 40.0));
        let walks = || DASH_WALKS.with(std::cell::Cell::get);
        let reads = || OPS_READ.with(std::cell::Cell::get);
        let mut dashed = 0;
        for v in scene.visible(scene.bounds().unwrap()) {
            let e = board.get(v.id).unwrap();
            let spine = v.geometry.spine.as_ref();
            for set in v.geometry.rough.iter().chain(&v.geometry.outline) {
                let painted = painted_ops(set, spine, &e.stroke, v.origin, camera.zoom);
                if !matches!(painted.2, Paint::Stroke { dashed: true, .. }) {
                    continue;
                }
                dashed += 1;
                let at = (set, spine, &e.stroke, v.origin, camera, corner, scale);
                let dash = dash_at(at.0, at.1, at.2, at.3, at.4, at.6);
                let (before, read) = (walks(), reads());
                let culled = path_kept(
                    at.0,
                    at.1,
                    at.2,
                    at.3,
                    at.4,
                    at.5,
                    at.6,
                    Some(&[]),
                    None,
                    dash,
                );
                assert!(
                    culled.is_none(),
                    "empty list paints: {} {:?}",
                    v.id,
                    set.kind
                );
                assert_eq!(walks(), before, "empty list walks: {} {:?}", v.id, set.kind);
                assert_eq!(
                    reads(),
                    read,
                    "empty list reads ops: {} {:?}",
                    v.id,
                    set.kind
                );
                path_kept(
                    at.0,
                    at.1,
                    at.2,
                    at.3,
                    at.4,
                    at.5,
                    at.6,
                    Some(&[0]),
                    None,
                    dash,
                );
                assert_eq!(walks(), before, "a kept list walks for the dash: {}", v.id);
                path_of(at.0, at.1, at.2, at.3, at.4, at.5, at.6);
                assert!(
                    walks() > before,
                    "the counter misses path_of's walk: {}",
                    v.id
                );
            }
        }
        assert!(dashed > 0, "the board paints no dashed set");
    }

    #[test]
    fn keeping_every_subpath_paints_what_the_whole_set_paints() {
        let board = all_kinds_board();
        let scene = Scene::build(&board, &MEASURE);
        let view = fitted(&scene);
        let (camera, scale, corner) = (view.camera, view.scale, (8.0, 40.0));
        for v in scene.visible(scene.bounds().unwrap()) {
            let e = board.get(v.id).unwrap();
            let spine = v.geometry.spine.as_ref();
            for set in v.geometry.rough.iter().chain(&v.geometry.outline) {
                let painted = painted_ops(set, spine, &e.stroke, v.origin, camera.zoom);
                let mut parts = Parts::default();
                let dash = walked_dash(set, &e.stroke, painted, camera, scale);
                traced(set, &e.stroke, painted, camera, scale, dash).trace_parts(None, &mut parts);
                let all: Vec<u32> = (0..parts.outlines.len() as u32).collect();
                let at = (set, spine, &e.stroke, v.origin, camera, corner, scale);
                assert_eq!(
                    format!(
                        "{:?}",
                        path_kept(
                            at.0,
                            at.1,
                            at.2,
                            at.3,
                            at.4,
                            at.5,
                            at.6,
                            Some(&all),
                            None,
                            dash_at(at.0, at.1, at.2, at.3, at.4, at.6)
                        )
                    ),
                    format!("{:?}", path_of(at.0, at.1, at.2, at.3, at.4, at.5, at.6)),
                    "direct {} {:?}",
                    v.id,
                    set.kind
                );
                assert_eq!(
                    format!(
                        "{:?}",
                        placed_parts(at.0, at.1, at.2, at.3, at.4, at.5, at.6, None)
                    ),
                    format!(
                        "{:?}",
                        placed_path(at.0, at.1, at.2, at.3, at.4, at.5, at.6)
                    ),
                    "held {} {:?}",
                    v.id,
                    set.kind
                );
            }
        }
    }

    #[test]
    fn path_of_strokes_the_placed_points_through_gpui() {
        let text = "placemat-board version=1\n\narrow \"aHead002\" {\n    from 0 0\n    seed 7\n    \
                    to 100 100\n    head start=none end=arrow\n    stroke \"#1e1e1e\" width=2 roughness=1 dash=solid\n    \
                    z \"a1\"\n}\n";
        let board = placemat_core::board::load(text.as_bytes()).unwrap().board;
        let stroke = board.paint_order().next().unwrap().stroke;
        let set = OpSet::new(
            SetKind::Undashed,
            vec![
                Op::Move(0.0, 0.0),
                Op::Line(40.5, 3.25),
                Op::Line(41.0, 60.0),
                Op::Move(-10.0, 5.0),
                Op::Line(-30.0, 25.0),
            ],
        );
        // Far out and off the f32 grid, so stroking then moving rounds apart from moving
        // then stroking.
        let (origin, corner, scale) = ((1.0e6 + 0.37, -3.0e5 - 0.81), (12.0, 34.0), 2.0);
        let camera = Camera::new((-0.81, 0.5), 1.7);
        let (Paint::Stroke { width, .. }, _) = set_paint(SetKind::Undashed, &stroke, camera.zoom)
        else {
            panic!("Undashed strokes");
        };
        let (drawn, _, _) = painted_ops(&set, None, &stroke, origin, camera.zoom);
        let step = thin_step_of(&set, &stroke, camera.zoom, scale);
        let segs = trace(paint::thinned(drawn.ops(), step), false, camera.zoom, scale);
        let offset = offset_of(corner, anchor_of(&set, None, &stroke, origin, camera));
        let direct = format!("{:?}", stroke_at(&segs, width, None, offset));
        let cached = format!(
            "{:?}",
            placed_path(&set, None, &stroke, origin, camera, corner, scale)
        );
        assert!(direct.starts_with("Some"), "the direct route builds");
        assert_ne!(
            direct, cached,
            "precondition: at this place the two routes round apart"
        );
        let got = format!(
            "{:?}",
            path_of(&set, None, &stroke, origin, camera, corner, scale)
        );
        assert_eq!(got, direct, "path_of strokes the placed points");
    }

    /// `set` traced into a Vec, then stroked by `stroke_at` or filled by `Outline::build` at
    /// its offset: the composition `path_of` must keep matching.
    fn composed(
        set: &OpSet,
        spine: Option<&OpSet>,
        stroke: &Stroke,
        origin: (f64, f64),
        view: View,
        corner: (f32, f32),
    ) -> Option<Path> {
        let (camera, scale) = (view.camera, view.scale);
        let (drawn, _, painted) = painted_ops(set, spine, stroke, origin, camera.zoom);
        let ops = paint::thinned(drawn.ops(), thin_step_of(set, stroke, camera.zoom, scale));
        let offset = offset_of(corner, anchor_of(set, spine, stroke, origin, camera));
        match painted {
            Paint::Stroke { width, .. } => {
                let dash = drawn_dash(set, spine, stroke, origin, view);
                stroke_at(&trace(ops, false, camera.zoom, scale), width, dash, offset)
            }
            Paint::Fill { nonzero } => {
                Outline::fill(trace(ops, true, camera.zoom, scale), !nonzero).build(offset)
            }
            _ => Outline::fill(trace(ops, true, camera.zoom, scale), true).build(offset),
        }
    }

    #[test]
    fn path_of_is_the_traced_segs_stroked_or_filled_at_the_offset() {
        let corner = (12.0, 34.0);
        let mut sets = 0;
        for board in [grid("grid-1000.board"), limits_board()] {
            let scene = Scene::build(&board, &MEASURE);
            for frame in [fitted, at_max_zoom] {
                for scale in [1.0, 2.0] {
                    let mut view = frame(&scene);
                    view.scale = scale;
                    for v in scene.visible(view.camera.view(VIEWPORT)) {
                        let e = board.get(v.id).unwrap();
                        let spine = v.geometry.spine.as_ref();
                        let painted = paint::painted(v.geometry, Detail::Full)
                            .chain(paint::painted(v.geometry, Detail::Simple));
                        for set in painted {
                            let (camera, origin) = (view.camera, v.origin);
                            let got = path_of(set, spine, &e.stroke, origin, camera, corner, scale);
                            let want = composed(set, spine, &e.stroke, origin, view, corner);
                            assert_eq!(format!("{got:?}"), format!("{want:?}"), "{}", v.id);
                            sets += 1;
                        }
                    }
                }
            }
        }
        assert!(sets > 1000, "the sweep paints the boards: {sets} sets");
    }

    #[test]
    fn path_of_builds_nothing_when_a_middle_point_is_not_finite_once_placed() {
        let stroke = Stroke::default();
        let camera = Camera::new((0.0, 0.0), 1.0);
        // A NaN mid-path, and a point finite until a far corner pushes it past f32::MAX.
        let cases = [(f64::NAN, (0.0, 0.0)), (3.0e38, (1.0e38, 0.0))];
        for kind in [SetKind::Undashed, SetKind::Fill] {
            for (x, corner) in cases {
                let ops = vec![
                    Op::Move(0.0, 0.0),
                    Op::Line(10.0, 0.0),
                    Op::Line(x, 5.0),
                    Op::Line(0.0, 10.0),
                ];
                let set = OpSet::new(kind, ops);
                let got = path_of(&set, None, &stroke, (0.0, 0.0), camera, corner, 1.0);
                assert!(
                    got.is_none(),
                    "{kind:?} at {x} from {corner:?} builds nothing"
                );
            }
        }
    }

    #[test]
    fn thin_ink_paints_only_its_spine_and_wide_ink_only_its_fill() {
        let board = freedraw_board();
        let scene = Scene::build(&board, &MEASURE);
        let v = scene.visible(scene.bounds().unwrap()).next().unwrap();
        let e = board.get(v.id).unwrap();
        let set = v.geometry.rough.first().unwrap();
        let spine = v.geometry.spine.as_ref().unwrap();
        let draft = Scene::draft(e, &Board::new(), &MEASURE);
        for (zoom, thin) in [(0.1, true), (1.0, false)] {
            let mut view = fitted(&scene);
            view.camera = Camera::new((0.0, 0.0), zoom);
            assert_eq!(ink_thin(e.stroke.width, zoom), thin, "zoom {zoom}");
            let want = if thin {
                let w = paint::walk(spine.ops(), v.origin, view.camera, view.scale);
                stroke_curves(w.segments, w.subpaths, 0.0, HAIRLINE_PX)
            } else {
                paint::walk(set.ops(), v.origin, view.camera, view.scale).fill_curves
            };
            let priced = shape(set, Some(spine), &e.stroke, v.origin, view).curves;
            assert_eq!(
                priced, want,
                "zoom {zoom}: the spine stroke when thin, else the fill"
            );
            let draws = preview_draws(e, &draft, view);
            let [Draw::Path(path, _)] = draws.as_slice() else {
                panic!("zoom {zoom}: one path, not {}", draws.len());
            };
            let polygon = |thin_ok: bool| {
                let drawn = if thin_ok { spine } else { set };
                let (camera, scale) = (view.camera, view.scale);
                let segs = trace(drawn.ops(), !thin_ok, camera.zoom, scale);
                let offset = offset_of((0.0, 0.0), camera.to_screen(drawn.origin_in(v.origin)));
                if thin_ok {
                    format!("{:?}", stroke_at(&segs, HAIRLINE_PX, None, offset).unwrap())
                } else {
                    format!("{:?}", Outline::fill(segs, false).build(offset).unwrap())
                }
            };
            assert_eq!(
                format!("{path:?}"),
                polygon(thin),
                "zoom {zoom}: what is painted"
            );
        }
    }

    #[test]
    fn ink_fills_nonzero_in_the_stroke_colour_and_never_dashes() {
        // A short dashed stroke, so a stroke of its outline would fit under the dash cap.
        let text = "placemat-board version=1\n\nfreedraw \"f7Hj2kLm\" {\n    at 0 0\n    seed 1\n    \
                    points 0 0 100 0 100 60\n    stroke \"#1e1e1e\" width=2 roughness=1 dash=dashed\n    \
                    z \"a8\"\n}\n";
        let board = placemat_core::board::load(text.as_bytes()).unwrap().board;
        let scene = Scene::build(&board, &MEASURE);
        let view = fitted(&scene);
        let v = scene.visible(scene.bounds().unwrap()).next().unwrap();
        let stroke = board.get(v.id).unwrap().stroke;
        let set = v.geometry.rough.first().unwrap();
        assert_eq!(set.kind, SetKind::Ink);
        let len = paint::walk(set.ops(), v.origin, view.camera, view.scale).len as f32;
        let width = stroke_px(stroke.width, view.camera.zoom);
        assert!(
            dash_array(stroke.dash, width, len).is_some(),
            "a stroke here would dash"
        );
        assert_eq!(
            drawn_dash(set, None, &stroke, v.origin, view),
            None,
            "ink ignores the dash style"
        );
        let built = path_of(
            set,
            None,
            &stroke,
            v.origin,
            view.camera,
            (0.0, 0.0),
            view.scale,
        );
        let built = format!("{:?}", built.unwrap());
        assert!(built.contains("even_odd: false"), "ink fills nonzero");
        // The same polygon as a fill, not a stroke of it.
        let mut as_fill = set.clone();
        as_fill.kind = SetKind::Fill;
        let filled = path_of(
            &as_fill,
            None,
            &stroke,
            v.origin,
            view.camera,
            (0.0, 0.0),
            view.scale,
        );
        let filled = format!("{:?}", filled.unwrap());
        assert_eq!(built, filled, "ink builds its polygon as a fill");
        for a in [Appearance::Light, Appearance::Dark] {
            let want = Some(paint::rgba(stroke.colour.shown(a)));
            assert_eq!(ink(SetKind::Ink, &stroke, Fill::None, a), want, "{a:?}");
        }
        // Solid heads keep even-odd.
        let Solids {
            pairs,
            stroke,
            origin,
            view,
        } = dashed_solids();
        let (solid, _) = pairs.first().unwrap();
        let head = path_of(
            solid,
            None,
            &stroke,
            origin,
            view.camera,
            (0.0, 0.0),
            view.scale,
        );
        assert!(
            format!("{:?}", head.unwrap()).contains("even_odd: true"),
            "Solid stays even-odd"
        );
    }

    #[test]
    fn a_dashed_arrows_solid_heads_price_as_undashed_fills() {
        let Solids {
            pairs,
            stroke,
            origin,
            view,
        } = dashed_solids();
        for (solid, fill) in &pairs {
            let (s, f) = (
                shape(solid, None, &stroke, origin, view),
                shape(fill, None, &stroke, origin, view),
            );
            assert_eq!(drawn_dash(solid, None, &stroke, origin, view), None);
            assert_eq!((s.curves, s.bounds, s.l1), (f.curves, f.bounds, f.l1));
        }
    }

    #[test]
    fn a_solid_head_builds_the_same_path_as_a_fill() {
        let Solids {
            pairs,
            stroke,
            origin,
            view,
        } = dashed_solids();
        let build = |set: &OpSet| {
            let path = path_of(
                set,
                None,
                &stroke,
                origin,
                view.camera,
                (0.0, 0.0),
                view.scale,
            );
            format!("{:?}", path.unwrap())
        };
        // Only the fill rule differs: a head is one loop, so even-odd fills it too.
        for (solid, fill) in &pairs {
            let solid = build(solid).replace("even_odd: true", "even_odd: false");
            assert_eq!(solid, build(fill));
        }
    }

    #[test]
    fn a_dashed_arrow_dashes_its_shaft_and_paints_its_heads_undashed() {
        let board = heads_board();
        let scene = Scene::build(&board, &MEASURE);
        let view = fitted(&scene);
        let v = scene
            .visible(scene.bounds().unwrap())
            .find(|v| v.id.as_str() == "dashed")
            .unwrap();
        let stroke = board.get(v.id).unwrap().stroke;
        let dashes: Vec<_> = v
            .geometry
            .rough
            .iter()
            .map(|s| drawn_dash(s, None, &stroke, v.origin, view))
            .collect();
        let (shaft, heads) = dashes.split_first().unwrap();
        assert!(shaft.is_some(), "{dashes:?}");
        assert!(
            !heads.is_empty() && heads.iter().all(Option::is_none),
            "{dashes:?}"
        );
    }

    #[test]
    fn each_set_kind_paints_in_its_shown_ink() {
        let stroke_colour = Colour::rgb(0xe0, 0x31, 0x31);
        let fill_colour = Colour::rgb(0xa5, 0xd8, 0xff);
        let mut stroke = Stroke::default();
        stroke.colour = stroke_colour;
        let filled = Fill::Colour {
            colour: fill_colour,
            style: FillStyle::Solid,
        };
        for a in [Appearance::Light, Appearance::Dark] {
            let shown = |c: Colour| Some(paint::rgba(c.shown(a)));
            assert_eq!(
                ink(SetKind::Stroke, &stroke, filled, a),
                shown(stroke_colour)
            );
            assert_eq!(
                ink(SetKind::Solid, &stroke, filled, a),
                shown(stroke_colour)
            );
            assert_eq!(
                ink(SetKind::Undashed, &stroke, Fill::None, a),
                shown(stroke_colour)
            );
            assert_eq!(
                ink(SetKind::Solid, &stroke, Fill::None, a),
                shown(stroke_colour)
            );
            assert_eq!(ink(SetKind::Fill, &stroke, filled, a), shown(fill_colour));
            assert_eq!(ink(SetKind::Sketch, &stroke, filled, a), shown(fill_colour));
            assert_eq!(ink(SetKind::Fill, &stroke, Fill::None, a), None);
            assert_eq!(ink(SetKind::Sketch, &stroke, Fill::None, a), None);
        }
    }

    /// More covered text than the glyph pool holds, with more of it on top just past either side
    /// of the window: the outer texts are culled at their boxes, so they take none of the pool.
    #[test]
    fn covered_labels_past_the_window_change_no_grant() {
        use placemat_core::board::{ElementId, Kind, Point as At, Seed, Text, ZKey};

        // Display text the hand face covers: letters, a tag and, past the cap, a cut mark.
        let line = format!(
            "\u{202E}{}",
            "\u{C6}r\u{F8}\u{41F}\u{440}\u{438}x".repeat(40)
        );
        let lines = [line.as_str(); 16].join("\n");
        let text = |name: String, x: i32| {
            let z = ZKey::new(&format!("{name}V")).unwrap();
            let kind = Kind::Text(Text::new(At::new(x, 0), lines.clone()));
            BoardItem::new(
                ElementId::new(&name).unwrap(),
                Seed::new(1).unwrap(),
                z,
                kind,
            )
        };
        let inner = replay::with(Board::new(), (10..30).map(|i| text(format!("a{i}"), 0)));
        let alone = Scene::build(&inner, &MEASURE);
        let width = alone.bounds().unwrap().x1;
        let mut view = fitted(&alone);
        view.camera = Camera::new((0.0, 0.0), 1.0);
        let (left, right) = (-width.ceil() as i32 - 1, VIEWPORT.0.ceil() as i32 + 1);
        let outer = [text("b1".into(), left), text("b2".into(), right)];
        let board = replay::with(inner.clone(), outer);
        let scene = Scene::build(&board, &MEASURE);

        let grants = |scene: &Scene, board: &Board| -> Vec<(String, Grant)> {
            let mut prices = PriceCache::default();
            plan(scene, board, view, None, &BTreeSet::new(), &mut prices)
                .iter()
                .map(|p| (p.v.id.to_string(), p.grant))
                .collect()
        };
        let want = grants(&alone, &inner);
        let labels = want.iter().filter(|(_, g)| g.label).count();
        assert!(0 < labels && labels < want.len(), "{labels} labels granted");
        assert_eq!(grants(&scene, &board), want);
    }

    /// More uncovered text than the glyph pool holds, on top and just further past the window
    /// than any label's overhang, leaves the pool to the label in view.
    #[test]
    fn a_label_in_view_keeps_its_glyphs_from_uncovered_text_past_the_window() {
        use placemat_core::board::{ElementId, Kind, Point as At, Seed, Text, ZKey};

        let text = |name: &str, x: i32, content: String| {
            let z = ZKey::new(&format!("{name}V")).unwrap();
            let kind = Kind::Text(Text::new(At::new(x, 0), content));
            let id = ElementId::new(name).unwrap();
            BoardItem::new(id, Seed::new(1).unwrap(), z, kind)
        };
        for (script, c) in [
            ("Hebrew", "\u{5E9}"),
            ("CJK", "\u{6F22}"),
            ("marks", "\u{5B8}"),
        ] {
            let line = c.repeat(256);
            let lines = [line.as_str(); 16].join("\n");
            let wide = replay::with(Board::new(), [text("w", 0, lines.clone())]);
            let width = Scene::build(&wide, &MEASURE).bounds().unwrap().x1;
            // 2 em of a text at size 20 is 40 units, and one more is out of reach.
            let left = -width.ceil() as i32 - 41;
            let right = VIEWPORT.0.ceil() as i32 + 41;
            for x in [left, right] {
                let outer = (10..27).map(|i| text(&format!("b{i}"), x, lines.clone()));
                let hello = text("a1", 100, "Hello".to_owned());
                let board = replay::with(Board::new(), std::iter::once(hello).chain(outer));
                let scene = Scene::build(&board, &MEASURE);
                let mut view = fitted(&scene);
                view.camera = Camera::new((0.0, 0.0), 1.0);
                let mut prices = PriceCache::default();
                let planned = plan(&scene, &board, view, None, &BTreeSet::new(), &mut prices);
                let hello = planned.iter().find(|p| p.v.id.as_str() == "a1").unwrap();
                assert!(hello.grant.label, "{script} at {x}: Hello lost its label");
                assert_eq!(planned.len(), 1, "{script} at {x}: only Hello is kept");
            }
        }
    }

    #[test]
    fn the_limits_board_at_fit_fills_the_glyph_pool_and_keeps_every_leaf() {
        let board = limits_board();
        let scene = Scene::build(&board, &MEASURE);
        let planned = plan(
            &scene,
            &board,
            fitted(&scene),
            None,
            &BTreeSet::new(),
            &mut PriceCache::default(),
        );
        let shade = planned
            .iter()
            .map(granted_shade)
            .fold(0, u64::saturating_add);
        assert!(shade <= SHADE_MAX, "{shade} shade granted");
        let items: Vec<Item> = planned.iter().map(|p| p.item.clone()).collect();
        let by_bytes = byte_only(planned);
        let glyphs: usize = by_bytes
            .iter()
            .filter(|p| p.grant.label)
            .map(|p| p.cost.glyphs)
            .sum();
        assert!(glyphs <= GLYPHS_MAX, "{glyphs} glyphs granted");
        assert!(GLYPHS_MAX - glyphs < 105, "only {glyphs} glyphs granted");
        let bytes = by_bytes
            .iter()
            .map(granted_bytes)
            .fold(0, u64::saturating_add);
        assert!(bytes <= PATH_BYTES_MAX, "{bytes} path bytes granted");
        let canvas = Rect::new(0.0, 0.0, VIEWPORT.0, VIEWPORT.1);
        let leaves = frame::leaves(&items, &board, &Selection::default(), canvas, SCALE);
        assert_eq!(
            leaves.len(),
            items.len(),
            "an unpainted item still has its leaf"
        );
    }

    #[test]
    fn the_ordinary_boards_paint_whole_at_fit_and_full_zoom() {
        let boards = [
            ("grid-1000", grid("grid-1000.board"), ZOOM_ON_ELEMENT),
            ("grid-10000", grid("grid-10000.board"), ZOOM_ON_ELEMENT),
            ("all kinds", all_kinds_board(), ZOOM),
        ];
        for (name, board, zoom) in &boards {
            let scene = Scene::build(board, &MEASURE);
            for (at, frame) in [FIT, *zoom] {
                let planned = plan(
                    &scene,
                    board,
                    frame(&scene),
                    None,
                    &BTreeSet::new(),
                    &mut PriceCache::default(),
                );
                for p in &planned {
                    assert!(
                        whole(&p.cost, &p.grant),
                        "{name} at {at} {}: {:?} for {:?}",
                        p.item.id,
                        p.grant,
                        p.cost
                    );
                }
            }
        }
    }

    /// A single shape zoomed to fill a large display charges more shade than the pool holds,
    /// and the solo cap still paints it whole.
    #[test]
    fn one_element_at_full_zoom_on_a_large_display_paints_whole() {
        const LARGE: (f64, f64) = (2560.0, 1440.0);
        // A box wider than the display, so the hachure lines still on it overflow the pool.
        let board = hachured_box(200);
        let scene = Scene::build(&board, &MEASURE);
        let mut view = fitted(&scene);
        view.viewport = LARGE;
        let id = scene
            .visible(scene.bounds().unwrap())
            .next()
            .map(|v| v.id)
            .unwrap();
        view.camera = Camera::new(
            (
                -LARGE.0 / 2.0 / Camera::MAX_ZOOM,
                -LARGE.1 / 2.0 / Camera::MAX_ZOOM,
            ),
            Camera::MAX_ZOOM,
        );
        let planned = plan(
            &scene,
            &board,
            view,
            None,
            &BTreeSet::new(),
            &mut PriceCache::default(),
        );
        let p = planned.iter().find(|p| p.v.id == id).unwrap();
        assert!(p.cost.full_shade > SHADE_MAX, "over the pool: {:?}", p.cost);
        assert!(whole(&p.cost, &p.grant), "{:?} for {:?}", p.grant, p.cost);
    }

    #[test]
    fn a_hachured_box_keeps_its_fill_at_full_zoom_unless_its_shade_overflows() {
        let board = hachured_box(1000);
        let scene = Scene::build(&board, &MEASURE);
        let planned = plan(
            &scene,
            &board,
            at_max_zoom(&scene),
            None,
            &BTreeSet::new(),
            &mut PriceCache::default(),
        );
        let p = &planned[0];
        assert!(
            p.grant.detail == Detail::Full || p.cost.full_shade > SHADE_MAX,
            "{:?}",
            p.cost
        );
        let by_bytes = byte_only(planned);
        let p = &by_bytes[0];
        assert_eq!(p.grant.detail, Detail::Full, "{:?}", p.cost);
        assert!(
            p.cost.full <= PATH_BYTES_MAX,
            "estimated {} bytes",
            p.cost.full
        );
    }

    #[test]
    fn the_largest_box_is_cut_to_the_canvas_and_hatched() {
        let board = hachured_box(1 << 24);
        let scene = Scene::build(&board, &MEASURE);
        let hidden = BTreeSet::new();
        let view = fitted(&scene);
        let planned = plan(
            &scene,
            &board,
            view,
            None,
            &hidden,
            &mut PriceCache::default(),
        );
        let p = &planned[0];
        assert_eq!(p.route, Route::Cut, "{:?}", p.cost);
        assert_eq!(p.grant.detail, Detail::Full, "{:?}", p.cost);
    }

    #[test]
    fn a_box_inside_the_canvas_drops_to_its_outline_when_full_overflows_the_pool() {
        let board = cross_hatched_boxes(1, 7000);
        let scene = Scene::build(&board, &MEASURE);
        let (hidden, view) = (BTreeSet::new(), fitted(&scene));
        let (mut prices, mut cuts) = (PriceCache::default(), CutStore::default());
        let planned = plan_cut(&scene, &board, view, None, &hidden, &mut prices, &mut cuts);
        let p = &planned[0];
        assert_eq!(p.grant.detail, Detail::Simple, "{:?}", p.cost);
        assert!(
            p.cost.full > PATH_BYTES_MAX,
            "Full would have fit: {:?}",
            p.cost
        );
        assert_eq!(
            cuts.made(),
            0,
            "inside the canvas there is nothing to cut away"
        );
    }

    /// Asserts the allocation rule: the pools hold everything granted, and an item was cut
    /// only when the next detail up cost more than was left at its turn, topmost first. Until
    /// an item is granted shade, what is left is the solo cap if that is larger. One item is paid
    /// by the slot, and then the pool holds its outline or nothing of it: a first item, or a later
    /// one raised after the pass, which is checked as the pass left it and once more at the end.
    /// Beside a payer that is cut, one more item may be raised to its own cut, last of all.
    fn assert_the_rule(name: &str, planned: &[Planned<'_>]) {
        let glyphs: usize = planned
            .iter()
            .filter(|p| p.grant.label)
            .map(|p| p.cost.glyphs)
            .sum();
        assert!(glyphs <= GLYPHS_MAX, "{name}: {glyphs} glyphs granted");
        let (mut bytes, mut shade) = (PATH_BYTES_MAX, SHADE_MAX);
        let (mut solo, mut slot, mut looked) = (true, true, 0_u64);
        let (mut raised, mut shared) = (None, None);
        for p in planned.iter().rev() {
            let paid = PathCost::new(granted_bytes(p), granted_shade(p));
            let (was, whole, paid) = match p.raised {
                None => {
                    let whole = PathCost::new(p.cost.full, p.cost.full_shade);
                    (p.grant.detail, whole, paid)
                }
                Some(r) => {
                    let raised = if r.left.shared {
                        &mut shared
                    } else {
                        &mut raised
                    };
                    assert!(raised.is_none(), "{name}: two items were raised alike");
                    let simple = r.was.detail == Detail::Simple;
                    let simple = simple.then_some((p.cost.simple, p.cost.simple_shade));
                    let (bytes, shade) = simple.unwrap_or_default();
                    *raised = Some((p, paid.bytes - bytes));
                    (r.was.detail, r.whole, PathCost::new(bytes, shade))
                }
            };
            let left = if solo {
                shade.max(SHADE_SOLO_MAX)
            } else {
                shade
            };
            // Past the fill limit Full is not offered, so only then may it go though it fits.
            let may_look = looked < FILL_SUBPATHS_MAX;
            match p.fill {
                FillLook::Absent => {}
                FillLook::Looked { subpaths } => {
                    assert!(may_look, "{name} {}: looked past the limit", p.item.id);
                    looked += subpaths;
                }
                FillLook::Skipped { at_least } => assert!(
                    !may_look || at_least.bytes > bytes || at_least.shade > left,
                    "{name} {}: skipped a fill whose outline fits",
                    p.item.id
                ),
            }
            let limited = matches!(p.fill, FillLook::Skipped { .. }) && !may_look;
            let up = match (p.cost.natural, was) {
                (Detail::Full, Detail::Simple) if limited => None,
                (Detail::Full, Detail::Simple) => Some((whole.bytes, whole.shade)),
                (Detail::Full | Detail::Simple, Detail::Dot) => {
                    Some((p.cost.simple, p.cost.simple_shade))
                }
                _ => None,
            };
            if let Some((b, s)) = up {
                assert!(
                    b > bytes || s > left,
                    "{name} {}: cut with {bytes} bytes and {left} shade left: {:?}",
                    p.item.id,
                    p.cost
                );
            }
            let (b, s) = (paid.bytes, paid.shade);
            let cut = p.route == Route::Cut && p.raised.is_none();
            assert!(
                !cut || solo || s <= SHADE_CUT_MAX,
                "{name} {}: a cut took {s} shade from the pool",
                p.item.id
            );
            assert!(
                b <= bytes && s <= left,
                "{name} {} overdrew a pool",
                p.item.id
            );
            bytes -= b;
            let short = cut && solo && s + SHADE_CUT_MAX > shade;
            if s > shade || short {
                assert!(slot, "{name} {}: the slot was spent", p.item.id);
                slot = false;
                shade = shade
                    .checked_sub(p.cost.simple_shade.min(s))
                    .unwrap_or(shade);
            } else {
                shade -= s;
            }
            solo &= s == 0;
        }
        if let Some((p, more)) = raised {
            let id = p.item.id;
            assert!(slot, "{name} {id}: raised without a slot");
            assert_eq!(p.grant.detail, Detail::Full, "{name} {id}");
            let shade = granted_shade(p);
            assert!(more <= bytes, "{name} {id}: raised past the bytes left");
            assert!(shade <= SHADE_SOLO_MAX, "{name} {id}: {shade} of the slot");
            (bytes, slot) = (bytes - more, false);
        }
        if let Some((p, more)) = shared {
            let id = p.item.id;
            assert!(!slot, "{name} {id}: shared a slot that was free");
            let was = p.raised.map(|r| r.was.detail);
            assert_ne!(was, Some(Detail::Full), "{name} {id}: was hatched before");
            let payer = planned.iter().find(|p| p.by_slot).unwrap();
            for p in [p, payer] {
                let got = (p.grant.detail, p.route);
                assert_eq!(got, (Detail::Full, Route::Cut), "{name} {}", p.item.id);
            }
            assert!(more <= bytes, "{name} {id}: raised past the bytes left");
            let shade = granted_shade(p);
            assert!(shade <= SHADE_SLOT_CUT_MAX, "{name} {id}: {shade}");
            let all: u64 = planned.iter().map(granted_bytes).sum();
            assert!(all <= SHARE_BYTES_MAX, "{name} {id}: {all} bytes");
        }
    }

    #[test]
    fn the_limits_board_at_full_zoom_degrades_only_what_the_pool_cannot_hold() {
        let board = limits_board();
        let scene = Scene::build(&board, &MEASURE);
        let planned = plan(
            &scene,
            &board,
            at_max_zoom(&scene),
            None,
            &BTreeSet::new(),
            &mut PriceCache::default(),
        );
        assert_the_rule("limits at zoom 30", &planned);
        let by_bytes = byte_only(planned);
        let top = by_bytes.last().unwrap();
        assert_eq!(
            top.grant.detail, top.cost.natural,
            "the topmost item is whole"
        );
    }

    #[test]
    fn the_stacked_boxes_at_fit_follow_the_rule() {
        let board = stacked_hachure_board();
        let scene = Scene::build(&board, &MEASURE);
        assert_the_rule(
            "stacked at fit",
            &plan(
                &scene,
                &board,
                fitted(&scene),
                None,
                &BTreeSet::new(),
                &mut PriceCache::default(),
            ),
        );
    }

    #[test]
    fn a_hundred_stacked_small_boxes_at_full_zoom_nearly_fill_the_pool() {
        let board = stacked_hachure_boxes(1000);
        let scene = Scene::build(&board, &MEASURE);
        let planned = plan(
            &scene,
            &board,
            at_max_zoom(&scene),
            None,
            &BTreeSet::new(),
            &mut PriceCache::default(),
        );
        assert_the_rule("small stacked at zoom 30", &planned);
        let planned = byte_only(planned);
        let full = planned
            .iter()
            .filter(|p| p.grant.detail == Detail::Full)
            .count();
        let bytes = planned
            .iter()
            .map(granted_bytes)
            .fold(0, u64::saturating_add);
        let per_box = planned
            .iter()
            .filter(|p| p.grant.detail == Detail::Full)
            .map(granted_bytes)
            .max()
            .unwrap_or(0)
            .max(1);
        // The number of Full boxes the pool holds at the current price of one.
        assert!(
            full as u64 >= PATH_BYTES_MAX / per_box,
            "only {full} boxes granted Full at {per_box} bytes each"
        );
        assert!(bytes > 48 << 20, "only {bytes} bytes granted");
        println!("PERF estimate small stacked at zoom 30: {bytes} bytes, {full} Full");
    }

    /// Every number a built path's Debug output writes, in order (curve points and terms).
    fn numbers(path: &Path) -> Vec<f64> {
        format!("{path:?}")
            .split(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == 'e'))
            .filter_map(|t| t.parse().ok())
            .collect()
    }

    #[test]
    fn path_of_lands_within_rounding_of_the_absolute_trace() {
        let text = "placemat-board version=1\n\narrow \"aHead002\" {\n    from 0 0\n    seed 7\n    \
                    to 100 100\n    head start=none end=arrow\n    stroke \"#1e1e1e\" width=2 roughness=1 dash=solid\n    \
                    z \"a1\"\n}\n";
        let board = placemat_core::board::load(text.as_bytes()).unwrap().board;
        let scene = Scene::build(&board, &MEASURE);
        let v = scene.visible(scene.bounds().unwrap()).next().unwrap();
        let stroke = board.get(v.id).unwrap().stroke;
        let set = OpSet::new(
            SetKind::Undashed,
            vec![
                Op::Move(0.0, 0.0),
                Op::Line(40.5, 3.25),
                Op::Line(41.0, 60.0),
                Op::Move(-10.0, 5.0),
                Op::Line(-30.0, 25.0),
            ],
        );
        let (origin, corner, scale) = ((1234.5, -987.25), (12.0, 34.0), 2.0);
        let camera = Camera::new((1000.0, -1100.0), 1.7);
        let (Paint::Stroke { width, .. }, _) = set_paint(SetKind::Undashed, &stroke, camera.zoom)
        else {
            panic!("Undashed strokes");
        };
        // Every point placed on the canvas, then stroked by gpui.
        let mut b = stroked(width);
        for op in set.ops() {
            let at = |x, y| {
                let (sx, sy) = paint::to_px((x, y), origin, camera);
                point(px(corner.0 + sx), px(corner.1 + sy))
            };
            match op {
                Op::Move(x, y) => b.move_to(at(x, y)),
                Op::Line(x, y) => b.line_to(at(x, y)),
                Op::Cubic(_) | _ => {}
            }
        }
        let absolute = numbers(&b.build().unwrap());
        let placed = numbers(&path_of(&set, None, &stroke, origin, camera, corner, scale).unwrap());
        assert!(absolute.len() > 20, "the stroke has curves");
        assert_eq!(placed.len(), absolute.len(), "the same curves");
        for (a, b) in placed.iter().zip(&absolute) {
            assert!((a - b).abs() <= 1e-3 * a.abs().max(1.0), "{a} against {b}");
        }
    }

    #[test]
    fn a_long_set_far_off_screen_stays_within_four_ulps_of_its_absolute_place() {
        // A fill strokes nothing, so the curves match one for one. 1e6 px out, f32 steps are
        // 1/16 px: the pinned bound is 0.25 px (four steps) on every number the path holds.
        let stroke = heads_board().paint_order().next().unwrap().stroke;
        let set = OpSet::new(
            SetKind::Fill,
            vec![
                Op::Move(0.0, 0.0),
                Op::Line(4000.0, 700.0),
                Op::Line(3000.0, 2500.0),
                Op::Line(-500.0, 1800.0),
            ],
        );
        let (origin, corner, scale) = ((1.0e6, -3.0e5), (12.0, 34.0), 2.0);
        for pan in [0.0, 0.37, 40.0] {
            let camera = Camera::new((-0.81 + pan / scale, 0.5), 1.0);
            let mut b = PathBuilder::fill();
            for op in set.ops() {
                let at = |x, y| {
                    let (sx, sy) = paint::to_px((x, y), origin, camera);
                    point(px(corner.0 + sx), px(corner.1 + sy))
                };
                match op {
                    Op::Move(x, y) => b.move_to(at(x, y)),
                    Op::Line(x, y) => b.line_to(at(x, y)),
                    Op::Cubic(_) | _ => {}
                }
            }
            let absolute = numbers(&b.build().unwrap());
            let placed =
                numbers(&path_of(&set, None, &stroke, origin, camera, corner, scale).unwrap());
            assert_eq!(placed.len(), absolute.len(), "pan {pan}: the same curves");
            for (a, b) in placed.iter().zip(&absolute) {
                assert!((a - b).abs() <= 0.25, "pan {pan}: {a} against {b}");
            }
        }
    }

    #[test]
    fn a_sets_outline_is_the_same_at_every_pan() {
        for board in [grid("grid-1000.board"), heads_board(), freedraw_board()] {
            let scene = Scene::build(&board, &MEASURE);
            let view = fitted(&scene);
            let moved = Camera::new(
                (view.camera.origin.0 + 0.37, view.camera.origin.1 - 40.0),
                view.camera.zoom,
            );
            let mut sets = 0;
            for v in scene.visible(view.camera.view(VIEWPORT)).take(60) {
                let e = board.get(v.id).unwrap();
                let spine = v.geometry.spine.as_ref();
                for set in v.geometry.rough.iter().chain(&v.geometry.outline) {
                    let at = |c| outline_of(set, spine, &e.stroke, v.origin, c, view.scale);
                    assert_eq!(at(view.camera), at(moved), "{} {:?}", v.id, set.kind);
                    assert_ne!(
                        anchor_of(set, spine, &e.stroke, v.origin, view.camera),
                        anchor_of(set, spine, &e.stroke, v.origin, moved),
                        "the anchor moves with the pan"
                    );
                    sets += 1;
                }
            }
            assert!(sets > 0, "the board painted sets");
        }
    }

    #[test]
    fn a_far_cubic_paints_as_many_lines_as_walk_counts() {
        // Second differences of 40 * sqrt(2) px: ceil(sqrt(56.6 / 2)) = 6 lines at scale 1.
        let ops = [
            Op::Move(0.0, 0.0),
            Op::Cubic([0.0, 40.0, 40.0, 40.0, 40.0, 0.0]),
        ];
        let lines = |camera: Camera| {
            let path = Outline::fill(trace(ops, false, camera.zoom, 1.0), true)
                .build((0.0, 0.0))
                .unwrap();
            (
                curve_count(&path),
                paint::walk(ops, (0.0, 0.0), camera, 1.0).segments,
            )
        };
        let near = lines(Camera::new((-10.0, -10.0), 1.0));
        assert_eq!(near, (6 + 1, 6), "six lines and the fill's closing one");
        let far = lines(Camera::new((-1.0e6 - 0.37, 1.0e6 + 0.81), 1.0));
        assert_eq!(far, near, "a million px out, walk counts the same");
        // Zoom 10 tolerates 0.3 px: ceil(sqrt(6 * 565.7 / (8 * 0.3))) = ceil(37.6) = 38 lines.
        let close = lines(Camera::new((-10.0, -10.0), 10.0));
        assert_eq!(close, (38 + 1, 38), "zoom 10: trace and walk agree");
        // With no Move the cubic starts at the local origin, not the canvas corner, and there
        // is no Move-opened contour to close, so no extra line.
        let bare = [Op::Cubic([0.0, 40.0, 40.0, 40.0, 40.0, 0.0])];
        let far_cam = Camera::new((-1.0e6 - 0.37, 1.0e6 + 0.81), 1.0);
        let path = Outline::fill(trace(bare, false, far_cam.zoom, 1.0), true)
            .build((0.0, 0.0))
            .unwrap();
        let walked = paint::walk(bare, (0.0, 0.0), far_cam, 1.0).segments;
        assert_eq!(
            curve_count(&path),
            walked,
            "far out, walk counts a bare cubic"
        );
    }

    /// The monotone curves a built path holds. `Path` keeps its curves private, so this
    /// counts the `PathCurve` names its Debug output writes, into a sink that keeps no text.
    fn curve_count(path: &Path) -> u64 {
        struct Names(u64);
        impl std::fmt::Write for Names {
            fn write_str(&mut self, s: &str) -> std::fmt::Result {
                // No other piece of that output is nine bytes starting with `P`, and this
                // runs per piece, so it skips the full comparison an unoptimised build pays.
                if s.len() == 9 && s.as_bytes()[0] == b'P' {
                    self.0 += 1;
                }
                Ok(())
            }
        }
        let mut names = Names(0);
        std::fmt::write(&mut names, format_args!("{path:?}")).unwrap();
        names.0
    }

    /// What measuring built sets against their curve bound found: the breaches, the worst
    /// ratio of real curves to the bound and the most real curves, each per set kind.
    #[derive(Default)]
    struct CurveTally {
        breaches: Vec<String>,
        worst: [f64; 2],
        most: [u64; 2],
    }

    impl CurveTally {
        fn merge(&mut self, other: Self) {
            self.breaches.extend(other.breaches);
            for k in 0..2 {
                self.worst[k] = self.worst[k].max(other.worst[k]);
                self.most[k] = self.most[k].max(other.most[k]);
            }
        }
    }

    /// Builds every set `p` would paint at its natural detail and tallies its real curves
    /// against the bound `shape` prices it at.
    fn tally_curves(
        name: &str,
        board: &Board,
        view: View,
        v: &Visible<'_>,
        natural: Detail,
    ) -> CurveTally {
        let mut tally = CurveTally::default();
        let Some(e) = board.get(v.id) else {
            return tally;
        };
        for set in paint::painted(v.geometry, natural) {
            let sh = shape(set, v.geometry.spine.as_ref(), &e.stroke, v.origin, view);
            let built = path_of(
                set,
                v.geometry.spine.as_ref(),
                &e.stroke,
                v.origin,
                view.camera,
                (0.0, 0.0),
                view.scale,
            );
            let Some(path) = built else {
                continue;
            };
            let curves = curve_count(&path);
            let k = usize::from(!matches!(set.kind, SetKind::Fill | SetKind::Solid));
            tally.worst[k] = tally.worst[k].max(curves as f64 / sh.curves.max(1) as f64);
            tally.most[k] = tally.most[k].max(curves);
            if curves > sh.curves {
                tally.breaches.push(format!(
                    "{name} {} {:?}: {curves} curves over a bound of {} ({} ops, dash {:?})",
                    v.id,
                    set.kind,
                    sh.curves,
                    set.ops().len(),
                    drawn_dash(set, v.geometry.spine.as_ref(), &e.stroke, v.origin, view)
                ));
            }
        }
        tally
    }

    /// `board` with only the elements whose id `keep` accepts.
    fn sampled(mut board: Board, keep: impl Fn(&str) -> bool) -> Board {
        let dropped: Vec<_> = board
            .elements()
            .filter(|e| !keep(e.id.as_str()))
            .map(|e| e.id.clone())
            .collect();
        for id in &dropped {
            board.remove(id);
        }
        board
    }

    /// Each element's kind, fill, heads and stroke: what a sample must not lose.
    fn traits(board: &Board) -> BTreeSet<String> {
        use placemat_core::board::Kind;
        board
            .elements()
            .map(|e| {
                let detail = match &e.kind {
                    Kind::Rect(b) | Kind::Ellipse(b) | Kind::Diamond(b) => format!("{:?}", b.fill),
                    Kind::Arrow(a) => format!("{:?}", a.heads),
                    Kind::Line(_) | Kind::Text(_) | Kind::Freedraw(_) | _ => String::new(),
                };
                let kind = std::mem::discriminant(&e.kind);
                format!("{kind:?} {detail} {:?}", e.stroke)
            })
            .collect()
    }

    #[test]
    fn built_sets_stay_within_their_curve_bound() {
        // The extremes boxes are a grid, `x{15 span + 3 fill + shape}`, and the stacked
        // boxes one box under 100 seeds. Keeping one shape per span and fill, rotating, still
        // pairs every span, fill and shape (x15 stays as the far arrow's end), and every 33rd
        // seed still spans the stack. Counting curves is most of the test's time.
        let extremes = |id: &str| {
            let i: usize = id[1..].parse().unwrap();
            let (span, fill, shape) = (i / 15, i % 15 / 3, i % 3);
            i >= 105 || i == 15 || shape == (span + fill) % 3
        };
        let stacked = |id: &str| id[1..].parse::<usize>().unwrap() % 33 == 0;
        let boards = [
            ("limits", limits_board()),
            ("all kinds", all_kinds_board()),
            ("extremes", sampled(extremes_board(), extremes)),
            ("stacked hachure", sampled(stacked_hachure_board(), stacked)),
            ("heads", heads_board()),
        ];
        assert_eq!(traits(&boards[2].1), traits(&extremes_board()));
        assert_eq!(traits(&boards[3].1), traits(&stacked_hachure_board()));
        assert_eq!((boards[2].1.len(), boards[3].1.len()), (41, 4));
        let scenes: Vec<Scene> = boards
            .iter()
            .map(|(_, b)| Scene::build(b, &MEASURE))
            .collect();
        let mut views = Vec::new();
        for ((name, board), scene) in boards.iter().zip(&scenes) {
            for (at, view) in [("fit", fitted(scene)), ("zoom 30", at_max_zoom(scene))] {
                let planned = plan(
                    scene,
                    board,
                    view,
                    None,
                    &BTreeSet::new(),
                    &mut PriceCache::default(),
                );
                views.push((format!("{name} at {at}"), board, view, planned));
            }
        }
        // Every item is measured alone, so one queue spans all the views, largest first: a
        // worker per core then never waits behind one view's biggest path.
        // The workers see each view's head and each item's visible element and natural detail,
        // never a plan, whose kept lists are not Sync.
        let heads: Vec<(&str, &Board, View)> = views
            .iter()
            .map(|(name, board, view, _)| (name.as_str(), *board, *view))
            .collect();
        let mut items: Vec<(usize, &Visible<'_>, Detail)> = views
            .iter()
            .enumerate()
            .flat_map(|(i, view)| view.3.iter().map(move |p| (i, &p.v, p.cost.natural)))
            .collect();
        let ops = |v: &Visible<'_>, natural: Detail| -> usize {
            paint::painted(v.geometry, natural)
                .map(|s| s.ops().len())
                .sum()
        };
        items.sort_by_key(|&(_, v, natural)| std::cmp::Reverse(ops(v, natural)));
        let next = std::sync::atomic::AtomicUsize::new(0);
        let workers = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
        let mut tallies: Vec<CurveTally> = views.iter().map(|_| CurveTally::default()).collect();
        std::thread::scope(|s| {
            let handles: Vec<_> = (0..workers)
                .map(|_| {
                    s.spawn(|| {
                        let mut found = Vec::new();
                        loop {
                            let n = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(&(i, v, natural)) = items.get(n) else {
                                break found;
                            };
                            let (name, board, view) = heads[i];
                            found.push((i, tally_curves(name, board, view, v, natural)));
                        }
                    })
                })
                .collect();
            for h in handles {
                for (i, tally) in h.join().unwrap() {
                    tallies[i].merge(tally);
                }
            }
        });
        let mut breaches = Vec::new();
        for ((name, ..), tally) in views.iter().zip(tallies) {
            let ([fill, stroke], [most_fill, most_stroke]) = (tally.worst, tally.most);
            println!(
                "PERF curves {name}: worst real/bound {fill:.3} fill, {stroke:.3} stroke, most \
                 curves {most_fill} fill, {most_stroke} stroke, {} breaches",
                tally.breaches.len()
            );
            assert!(most_stroke > 0, "{name}: no stroke curves counted");
            breaches.extend(tally.breaches);
        }
        breaches.sort();
        assert!(
            breaches.is_empty(),
            "{} breaches: {breaches:#?}",
            breaches.len()
        );
    }

    /// What one binning pass over a frame found.
    #[derive(Debug, Default)]
    struct Binned {
        /// Sets whose binned bytes exceed their estimate.
        overruns: Vec<String>,
        /// Sets whose cached or fresh shade falls under GPUI's evaluations.
        under: Vec<String>,
        /// The worst ratio of binned bytes to estimate.
        worst: f64,
        /// How many sets binned any bytes.
        sets: usize,
        /// The granted sets' summed e1, counting inked sets only.
        frame_e1: f64,
        /// The granted sets' summed cached shade.
        frame_shade: f64,
        /// The largest cached shade granted to one item, summed over its sets.
        item_shade_max: f64,
    }

    /// GPUI's shader evaluations for one binned path: per tile, one per covered pixel inside
    /// the content mask plus one per listed curve at each pixel inside the curves' box.
    fn e1_of(paints: &[PathPaint], tiles: &[PathTile]) -> f64 {
        let Some(paint) = paints.first() else {
            return 0.0;
        };
        let mb = paint.content_mask.bounds;
        let (mx0, my0) = (f64::from(mb.origin.x.0), f64::from(mb.origin.y.0));
        let (mx1, my1) = (
            mx0 + f64::from(mb.size.width.0),
            my0 + f64::from(mb.size.height.0),
        );
        // Pixel centres in [lo, hi).
        let n = |lo: f64, hi: f64| ((hi - 0.5).ceil() - (lo - 0.5).ceil()).max(0.0);
        let mut e1 = 0.0;
        for t in tiles {
            let qx0 = f64::from(t.top_left.x).clamp(mx0, mx1);
            let qy0 = f64::from(t.top_left.y).clamp(my0, my1);
            let qx1 = f64::from(t.bottom_right.x).clamp(qx0, mx1);
            let qy1 = f64::from(t.bottom_right.y).clamp(qy0, my1);
            let bx0 = qx0.max(f64::from(t.curves_top_left.x));
            let by0 = qy0.max(f64::from(t.curves_top_left.y));
            let bx1 = qx1.min(f64::from(t.curves_bottom_right.x) + 1e-3);
            let by1 = qy1.min(f64::from(t.curves_bottom_right.y) + 1e-3);
            e1 += n(qx0, qx1) * n(qy0, qy1) + n(bx0, bx1) * n(by0, by1) * f64::from(t.curve_count);
        }
        e1
    }

    /// The bytes and e1 GPUI's CPU binning gives `path` under the canvas clip. Bytes are in the
    /// units `path_cost` estimates: one paint, each curve listing and each kept tile.
    fn bin(path: Path, view: View) -> (u64, f64) {
        let (paints, listings, tiles) = binned(path, view);
        let bytes = 112 * paints.len() as u64 + 40 * listings + 56 * tiles.len() as u64;
        (bytes, e1_of(&paints, &tiles))
    }

    /// `path` as GPUI bins it under the canvas clip: its paint, how many curve listings it
    /// uploads and its kept tiles.
    fn binned(path: Path, view: View) -> (Vec<PathPaint>, u64, Vec<PathTile>) {
        let clip = ContentMask {
            bounds: Bounds::new(
                point(px(0.0), px(0.0)),
                size(px(view.viewport.0 as f32), px(view.viewport.1 as f32)),
            ),
        };
        let ink = Background::from(Rgba::default());
        let painted = PaintedPath::new(path, view.scale as f32, clip, ink);
        let (mut paints, mut curves, mut tiles) = (Vec::new(), Vec::new(), Vec::new());
        painted.append_to(&mut paints, &mut curves, &mut tiles);
        (paints, curves.len() as u64, tiles)
    }

    /// The prices of `p`'s rough sets painted whole when the frame skipped its fill or cut it, and
    /// the table their kept lists sit in, through `prices`. None when the plan priced them so
    /// itself.
    fn price_whole(
        p: &Planned<'_>,
        board: &Board,
        view: View,
        prices: &mut PriceCache,
    ) -> Option<(Vec<Priced>, Culls)> {
        if p.route == Route::Whole && !matches!(p.fill, FillLook::Skipped { .. }) {
            return None;
        }
        let mut culls = Culls::default();
        let (rough, _) = every_set(p, board, view, prices, &mut culls);
        Some((rough, culls))
    }

    impl Binned {
        /// Bins `path` and checks its bytes and shade against its `cached` price and against
        /// `fresh`, one worked out apart from the plan. Returns its e1.
        fn check(
            &mut self,
            label: &str,
            path: Path,
            view: View,
            cached: PathCost,
            fresh: PathCost,
        ) -> f64 {
            let (real, e1) = bin(path, view);
            self.sets += usize::from(real > 0);
            self.worst = self.worst.max(real as f64 / fresh.bytes.max(1) as f64);
            for (which, bytes) in [("a fresh", fresh.bytes), ("the cached", cached.bytes)] {
                if real > bytes {
                    self.overruns
                        .push(format!("{label}: {real} bytes binned over {which} {bytes}"));
                }
            }
            if (cached.shade as f64) < e1 || (fresh.shade as f64) < e1 {
                self.under.push(format!(
                    "{label}: e1 {e1:.0} over cached {} / fresh {}",
                    cached.shade, fresh.shade
                ));
            }
            e1
        }
    }

    /// Bins every set of `board` in `view` and checks its bytes and shade against GPUI's. A
    /// Full item is binned at Simple too, since the allocator can step it down to those sets. A
    /// fill the frame cut is binned from the stored cut it paints, and whole as well, since
    /// another view of it could be granted whole.
    fn bin_frame(name: &str, scene: &Scene, board: &Board, view: View) -> Binned {
        let mut binned = Binned::default();
        let (mut prices, mut cuts) = (PriceCache::default(), CutStore::default());
        let hidden = BTreeSet::new();
        for p in plan_cut(scene, board, view, None, &hidden, &mut prices, &mut cuts) {
            let Some(e) = board.get(p.item.id) else {
                continue;
            };
            let spine = p.v.geometry.spine.as_ref();
            let inked = |kind| ink(kind, &e.stroke, fill_of(&e.kind), view.appearance).is_some();
            let step_down = match p.cost.natural {
                Detail::Full => Some(Detail::Simple),
                Detail::Simple | Detail::Dot | _ => None,
            };
            let mut item_shade = 0.0;
            for index in (0..p.fill_sets()).filter(|&i| p.is_cut(i)) {
                let set = &p.v.geometry.rough[index];
                let priced = p.rough[index];
                let cached = PathCost::new(priced.bytes, priced.shade);
                let at = hatch_cut::anchor(p.v.origin, view);
                let fresh = hatch_cut::fresh_cut(set, e, p.v.origin, view).cost(at, clip_of(view));
                binned.frame_shade += cached.shade as f64;
                item_shade += cached.shade as f64;
                if let Some(path) = cuts.path(p.v.rank, index, (0.0, 0.0)) {
                    let label = format!("{name} {} cut {:?}", p.item.id, set.kind);
                    let e1 = binned.check(&label, path, view, cached, fresh);
                    binned.frame_e1 += if inked(set.kind) { e1 } else { 0.0 };
                }
            }
            // A skipped fill could still be granted in another frame, so it is binned all the same.
            let alone = price_whole(&p, board, view, &mut PriceCache::default());
            for detail in std::iter::once(p.cost.natural).chain(step_down) {
                // Each detail's sets pair with the prices cached for that detail.
                let (cached, culls): (&[Priced], &Culls) = match (detail, &alone) {
                    (Detail::Full, Some((rough, culls))) => (rough, culls),
                    (Detail::Full, None) => (&p.rough, prices.culls()),
                    (Detail::Simple, _) => (&p.simple, prices.culls()),
                    (Detail::Dot | _, _) => (&[], prices.culls()),
                };
                assert_eq!(
                    cached.len(),
                    paint::painted(p.v.geometry, detail).count(),
                    "{name} {} {detail:?}: every set is binned",
                    p.item.id
                );
                for (index, (set, cached)) in
                    paint::painted(p.v.geometry, detail).zip(cached).enumerate()
                {
                    let kept = culls.kept(cached.culled);
                    let fresh = price(set, spine, &e.stroke, p.v.origin, view, kept);
                    let built = path_kept(
                        set,
                        spine,
                        &e.stroke,
                        p.v.origin,
                        view.camera,
                        (0.0, 0.0),
                        view.scale,
                        kept,
                        None,
                        cached.pattern(),
                    );
                    let Some(path) = built else {
                        continue;
                    };
                    let label = format!("{name} {} {detail:?} {:?}", p.item.id, set.kind);
                    let cost = |p: &Priced| PathCost::new(p.bytes, p.shade);
                    let e1 = binned.check(&label, path, view, cost(cached), cost(&fresh));
                    if detail == p.grant.detail && !p.is_cut(index) {
                        binned.frame_shade += cached.shade as f64;
                        item_shade += cached.shade as f64;
                        binned.frame_e1 += if inked(set.kind) { e1 } else { 0.0 };
                    }
                }
            }
            binned.item_shade_max = binned.item_shade_max.max(item_shade);
        }
        binned
    }

    /// Asserts every set of `board` bins within its estimate in the view `at` frames, prints
    /// the worst real/estimate ratio, and returns how many sets binned any bytes.
    fn assert_binned_within(name: &str, board: &Board, at: (&str, fn(&Scene) -> View)) -> usize {
        let scene = Scene::build(board, &MEASURE);
        let name = format!("{name} at {}", at.0);
        let b = bin_frame(&name, &scene, board, (at.1)(&scene));
        eprintln!("PERF binned {name}: worst real/estimate {:.3}", b.worst);
        assert!(
            b.overruns.is_empty(),
            "{} overruns: {:#?}",
            b.overruns.len(),
            b.overruns
        );
        b.sets
    }

    /// The two sub-pixel pans the shade guard also runs at, in logical px.
    const PANS: &[(f64, f64)] = &[(0.125, 0.25), (0.3, 0.45)];

    /// Asserts every set of `board` bins within its byte estimate and its cached and fresh
    /// shade cover e1, in the view `at` frames and at each of `pans`. Returns the unpanned pass.
    fn assert_shaded_within(
        name: &str,
        board: &Board,
        at: (&str, fn(&Scene) -> View),
        pans: &[(f64, f64)],
    ) -> Binned {
        let scene = Scene::build(board, &MEASURE);
        let view = (at.1)(&scene);
        let panned = pans.iter().map(|&(dx, dy)| {
            let mut v = view;
            v.camera.pan(dx, dy);
            ((dx, dy), v)
        });
        let mut first = None;
        for ((dx, dy), v) in std::iter::once(((0.0, 0.0), view)).chain(panned) {
            let label = format!("{name} at {} pan ({dx}, {dy})", at.0);
            let b = bin_frame(&label, &scene, board, v);
            // A frame with no inked e1 has no meaningful ratio, so say so rather than divide.
            let ratio = if b.frame_e1 > 0.0 {
                format!("{:.2}", b.frame_shade / b.frame_e1)
            } else {
                "no e1".to_owned()
            };
            eprintln!(
                "PERF shaded {label}: worst real/estimate {:.3}, frame shade/e1 {ratio}",
                b.worst
            );
            // One item is paid beside the pool, and never past the slot.
            assert!(
                b.frame_shade <= SHADE_MAX as f64 + b.item_shade_max,
                "{label}: granted frame shade {} over the pool of {SHADE_MAX} and the largest item's {}",
                b.frame_shade,
                b.item_shade_max
            );
            assert!(
                b.item_shade_max <= SHADE_SOLO_MAX as f64,
                "{label}: one item granted {} shade, over the solo cap of {SHADE_SOLO_MAX}",
                b.item_shade_max
            );
            assert!(
                b.overruns.is_empty(),
                "{} overruns: {:#?}",
                b.overruns.len(),
                b.overruns
            );
            assert!(
                b.under.is_empty(),
                "{} sets shade under e1: {:#?}",
                b.under.len(),
                b.under
            );
            first.get_or_insert(b);
        }
        first.unwrap()
    }

    /// Asserts the unpanned frame's shade over e1 stays within 1.5 times the measured ratio.
    fn assert_ratio_within(name: &str, b: &Binned, measured: f64) {
        let ratio = b.frame_shade / b.frame_e1.max(1.0);
        assert!(b.frame_e1 > 0.0, "{name}: no inked set binned");
        assert!(
            ratio <= 1.5 * measured,
            "{name}: shade/e1 {ratio:.2} over 1.5 x {measured}"
        );
    }

    const FIT: (&str, fn(&Scene) -> View) = ("fit", fitted);
    const ZOOM: (&str, fn(&Scene) -> View) = ("zoom 30", at_max_zoom);
    const ZOOM_ON_ELEMENT: (&str, fn(&Scene) -> View) = ("zoom 30", on_first_element);

    /// The first three boxes of a stack: each set is priced alone, so more copies only
    /// repeat the measurement, while three seeds still vary the hachure.
    fn three_of(stack: &Board) -> Board {
        let mut b = Board::new();
        for e in stack.elements().take(3) {
            b.insert(e.clone()).unwrap();
        }
        b
    }

    #[test]
    fn binned_grids_stay_within_their_estimate() {
        for (name, fit, zoom) in [
            ("grid-1000.board", 5.00, 60.9),
            ("grid-10000.board", 1.60, 33.7),
        ] {
            let board = grid(name);
            assert_ratio_within(name, &assert_shaded_within(name, &board, FIT, PANS), fit);
            let b = assert_shaded_within(name, &board, ZOOM_ON_ELEMENT, PANS);
            assert!(b.sets > 0, "{name} at zoom 30 binned no set");
            assert_ratio_within(name, &b, zoom);
        }
    }

    #[test]
    fn binned_limits_at_fit_stay_within_their_estimate() {
        assert_shaded_within("limits", &limits_board(), FIT, PANS);
    }

    #[test]
    fn binned_limits_at_full_zoom_stay_within_their_estimate() {
        assert_shaded_within("limits", &limits_board(), ZOOM, &[]);
    }

    #[test]
    fn binned_kinds_stay_within_their_estimate() {
        let board = all_kinds_board();
        let fit = assert_shaded_within("all kinds", &board, FIT, PANS);
        assert_ratio_within("all kinds fit", &fit, 3.00);
        let zoom = assert_shaded_within("all kinds", &board, ZOOM, PANS);
        assert_ratio_within("all kinds zoom 30", &zoom, 16.8);
    }

    #[test]
    fn binned_extremes_at_fit_stay_within_their_estimate() {
        assert_shaded_within("extremes", &extremes_board(), FIT, &[]);
    }

    #[test]
    fn binned_extremes_at_full_zoom_stay_within_their_estimate() {
        assert_shaded_within("extremes", &extremes_board(), ZOOM, &[]);
    }

    #[test]
    fn binned_stacked_boxes_stay_within_their_estimate() {
        for (name, stack) in [
            ("stacked hachure", stacked_hachure_board()),
            ("small stacked", stacked_hachure_boxes(1000)),
        ] {
            let board = three_of(&stack);
            assert_shaded_within(name, &board, FIT, PANS);
            assert_shaded_within(name, &board, ZOOM, PANS);
        }
    }

    #[test]
    fn binned_hachured_boxes_stay_within_their_estimate() {
        for (name, side) in [("hachured box", 1000), ("largest box", 1 << 24)] {
            let board = hachured_box(side);
            assert_binned_within(name, &board, FIT);
            assert_binned_within(name, &board, ZOOM);
        }
    }

    #[test]
    fn binned_heads_stay_within_their_estimate() {
        let board = heads_board();
        assert_binned_within("heads", &board, FIT);
        assert_binned_within("heads", &board, ZOOM);
    }

    /// A straight line, a rough diagonal line, a rough box and a smooth diamond, `tenths` wide in
    /// `dash`, all starting at the origin so a view centred there frames their caps and corners.
    fn caps_board(tenths: u16, dash: &str) -> Board {
        let w = f64::from(tenths) / 10.0;
        let stroke = format!("stroke \"#1e1e1e\" width={w}");
        let text = format!(
            "placemat-board version=1\n\n\
             line \"capLine0\" {{\n    at 0 0\n    seed 1\n    points 0 0 200 0\n    {stroke} roughness=0 dash={dash}\n    z \"a1\"\n}}\n\n\
             line \"capDiag0\" {{\n    at 0 0\n    seed 2\n    points 0 0 150 110\n    {stroke} roughness=1 dash={dash}\n    z \"a2\"\n}}\n\n\
             rect \"capRect0\" {{\n    at 0 0\n    seed 3\n    size 200 100\n    fill none\n    {stroke} roughness=1 dash={dash}\n    z \"a3\"\n}}\n\n\
             diamond \"capDiam0\" {{\n    at 0 0\n    seed 4\n    size 200 100\n    fill none\n    {stroke} roughness=0 dash={dash}\n    z \"a4\"\n}}\n"
        );
        placemat_core::board::load(text.as_bytes()).unwrap().board
    }

    #[test]
    fn binned_wide_caps_stay_within_their_estimate() {
        // (tenths, zoom) for device-logical widths of 3, 4, 33, 132, 528 and 600 px, so the cap
        // price crosses each of tiny-skia's powers of two.
        let cases = [
            (30, 1.0),
            (40, 1.0),
            (330, 1.0),
            (1000, 1.32),
            (1000, 5.28),
            (1000, 6.0),
        ];
        for dash in ["solid", "dotted"] {
            for (tenths, zoom) in cases {
                let board = caps_board(tenths, dash);
                let scene = Scene::build(&board, &MEASURE);
                let mut view = fitted(&scene);
                let half = (VIEWPORT.0 / 2.0, VIEWPORT.1 / 2.0);
                view.camera = Camera::new((-half.0 / zoom, -half.1 / zoom), zoom);
                let name = format!("caps {dash} {tenths} tenths at zoom {zoom}");
                let b = bin_frame(&name, &scene, &board, view);
                eprintln!("PERF binned {name}: worst real/estimate {:.3}", b.worst);
                assert!(
                    b.overruns.is_empty(),
                    "{} overruns: {:#?}",
                    b.overruns.len(),
                    b.overruns
                );
                assert!(b.sets >= 4, "{name}: only {} sets binned", b.sets);
            }
        }
    }

    #[test]
    fn a_wide_line_prices_its_round_caps() {
        let board = caps_board(330, "solid");
        let scene = Scene::build(&board, &MEASURE);
        let mut view = fitted(&scene);
        view.camera = Camera::new((-100.0, -100.0), 1.0);
        let v = scene
            .visible(scene.bounds().unwrap())
            .find(|v| v.id.as_str() == "capLine0")
            .unwrap();
        let e = board.get(v.id).unwrap();
        let set = v.geometry.rough.first().unwrap();
        assert!(
            set.kind == SetKind::Stroke,
            "the line's first set is its stroke"
        );
        let w = paint::walk(set.ops(), v.origin, view.camera, view.scale);
        let width = stroke_px(e.stroke.width, 1.0);
        assert!(round_caps(width), "33 px rounds");
        let priced = shape(set, None, &e.stroke, v.origin, view).curves;
        assert_eq!(
            priced,
            stroke_curves(w.segments, w.subpaths, 0.0, width),
            "priced round"
        );
        assert!(
            priced > stroke_curves(w.segments, w.subpaths, 0.0, 1.0),
            "a round cap costs more than a butt one"
        );
    }

    /// The median and maximum of `v`.
    fn spread(mut v: Vec<f64>) -> (f64, f64) {
        v.sort_by(f64::total_cmp);
        (v[v.len() / 2], v[v.len() - 1])
    }

    /// `board` without its freedraws.
    fn without_ink(board: Board) -> Board {
        use placemat_core::board::Kind;
        let ink: BTreeSet<String> = board
            .elements()
            .filter(|e| matches!(e.kind, Kind::Freedraw(_)))
            .map(|e| e.id.as_str().to_owned())
            .collect();
        sampled(board, move |id| !ink.contains(id))
    }

    #[test]
    #[ignore = "a timing table, not a check; run with heavy make app-perf"]
    fn bench_frame_phases() {
        use placemat_core::board::Kind;
        use std::time::Instant;
        let ms = |t: Instant| t.elapsed().as_secs_f64() * 1e3;
        let boards = [
            ("grid-10000", grid("grid-10000.board")),
            ("grid-10000-no-ink", without_ink(grid("grid-10000.board"))),
            ("grid-1000", grid("grid-1000.board")),
            ("limits", limits_board()),
            ("extremes", extremes_board()),
            ("stacked", three_of(&stacked_hachure_board())),
        ];
        println!(
            "PHASE board view scale | items dots paths curves ink-curves entries records | plan \
             build feed bin append total plan-hit cull cached rekey, median ms [max]"
        );
        for (name, board) in &boards {
            // What the app opens: an outline scene with its topmost fills built.
            let scene = Scene::outline(board, &MEASURE);
            let mut fills = FillStore::prebuilt(&scene, crate::viewer::fills::PREBUILD_MAX_BYTES);
            // The subpath rows count every fill, which only a full scene holds.
            let full = Scene::build(board, &MEASURE);
            let views = if *name == "limits" {
                vec![FIT, ZOOM_ON_ELEMENT]
            } else if *name == "extremes" || *name == "stacked" {
                vec![ZOOM, ZOOM_ON_ELEMENT]
            } else {
                vec![FIT]
            };
            for (at, frame) in views {
                for scale in [1.0, 2.0] {
                    let mut view = frame(&scene);
                    view.scale = scale;
                    let clip = ContentMask {
                        bounds: Bounds::new(
                            point(px(0.0), px(0.0)),
                            size(px(view.viewport.0 as f32), px(view.viewport.1 as f32)),
                        ),
                    };
                    let colour = Background::from(Rgba::default());
                    // plan (a miss), build, feed, bin, append, total, plan-hit, cull, cached,
                    // rekey
                    let mut t: [Vec<f64>; 10] = Default::default();
                    // One outline cache for the pans: it paints the first frame direct, admits on
                    // the second and re-places the rest, so its median is the pan hit and its max
                    // the admission frame.
                    let mut outlines = OutlineCache::default();
                    // A second cache fed the re-keying view, so every frame is the re-key frame.
                    let mut rekeyed = OutlineCache::default();
                    let mut counts = [0_usize; 5];
                    // One untimed plan warms the cache the hit column reuses across pans.
                    let mut warm = PriceCache::default();
                    plan_built(&scene, board, view, &mut warm, &mut fills);
                    // The miss column re-keys one long-lived cache: its zoom alternates by one
                    // ulp, which changes the key and nothing a frame draws.
                    let mut cold = PriceCache::default();
                    // What the miss column cut, read back by every column that paints its plan.
                    let mut cuts = CutStore::default();
                    let hidden = BTreeSet::new();
                    // Step one ulp inward from either zoom bound, so the clamp in
                    // `Camera::new` cannot undo the re-key.
                    let zoom = view.camera.zoom;
                    let other = if zoom.next_up() <= Camera::MAX_ZOOM {
                        zoom.next_up()
                    } else {
                        zoom.next_down()
                    };
                    let zooms = [zoom, other];
                    let mut last = None;
                    let mut sign = 1.0;
                    for i in 0..15 {
                        // Each frame pans a device pixel, back and forth, as a drag would.
                        view.camera.origin.0 += sign / (view.camera.zoom * scale);
                        sign = -sign;
                        let mut missed = view;
                        missed.camera = Camera::new(view.camera.origin, zooms[i % 2]);
                        let bits = missed.camera.zoom.to_bits();
                        assert_ne!(last, Some(bits), "each miss frame re-keys the cache");
                        last = Some(bits);
                        let start = Instant::now();
                        let planned = super::plan(
                            &scene,
                            board,
                            missed,
                            None,
                            &hidden,
                            &mut Previews::default(),
                            &mut cold,
                            &mut fills,
                            &mut cuts,
                        );
                        t[0].push(ms(start));
                        let culls = cold.culls();
                        let painting = || {
                            planned
                                .iter()
                                .filter(|p| !matches!(p.grant.detail, Detail::Dot))
                                .flat_map(|p| {
                                    let e = board.get(p.item.id).unwrap();
                                    // Indexed before the ink skip, as `build` counts slots.
                                    p.sets().enumerate().map(move |(i, set)| (p, e, i, set))
                                })
                                .filter(|(_, e, _, set)| {
                                    ink(set.kind, &e.stroke, fill_of(&e.kind), view.appearance)
                                        .is_some()
                                })
                        };
                        // Paths by `path_kept` with the plan's kept lists, the direct route master
                        // paints every frame, and cut fills from their store; labels left out,
                        // each flagged when ink.
                        let start = Instant::now();
                        let mut paths = Vec::new();
                        for (p, e, i, set) in painting() {
                            let spine = p.v.geometry.spine.as_ref();
                            let corner = (0.0, 0.0);
                            let built = if p.is_cut(i) {
                                cuts.path(p.v.rank, i, corner)
                            } else {
                                path_kept(
                                    set,
                                    spine,
                                    &e.stroke,
                                    p.v.origin,
                                    view.camera,
                                    corner,
                                    scale,
                                    p.kept(culls, i),
                                    p.starts(culls, i),
                                    p.dash(i),
                                )
                            };
                            if let Some(path) = built {
                                paths.push((path, matches!(e.kind, Kind::Freedraw(_))));
                            }
                        }
                        t[1].push(ms(start));
                        // The same points into a fill builder: feeding and flattening, no stroking.
                        // A cut fill is fed from its own points, so it is left out.
                        let start = Instant::now();
                        for (p, e, _, set) in painting().filter(|(p, _, i, _)| !p.is_cut(*i)) {
                            let spine = p.v.geometry.spine.as_ref();
                            let zoom = view.camera.zoom;
                            let (drawn, _, painted) =
                                painted_ops(set, spine, &e.stroke, p.v.origin, zoom);
                            let filled = !matches!(painted, Paint::Stroke { .. });
                            let step = thin_step_of(set, &e.stroke, zoom, scale);
                            let ops = paint::thinned(drawn.ops(), step);
                            std::hint::black_box(
                                Outline::fill(trace(ops, filled, zoom, scale), true)
                                    .build((0.0, 0.0)),
                            );
                        }
                        t[2].push(ms(start));
                        let start = Instant::now();
                        let binned: Vec<(PaintedPath, bool)> = paths
                            .into_iter()
                            .map(|(path, is_ink)| {
                                (PaintedPath::new(path, scale as f32, clip, colour), is_ink)
                            })
                            .collect();
                        t[3].push(ms(start));
                        let start = Instant::now();
                        let (mut paints, mut curves, mut tiles) =
                            (Vec::new(), Vec::new(), Vec::new());
                        let mut ink_curves = 0;
                        for (painted, is_ink) in &binned {
                            let before = curves.len();
                            painted.append_to(&mut paints, &mut curves, &mut tiles);
                            if *is_ink {
                                ink_curves += curves.len() - before;
                            }
                        }
                        t[4].push(ms(start));
                        let n = t[0].len() - 1;
                        t[5].push(t[0][n] + t[1][n] + t[3][n] + t[4][n]);
                        let start = Instant::now();
                        std::hint::black_box(plan_built(
                            &scene, board, view, &mut warm, &mut fills,
                        ));
                        t[6].push(ms(start));
                        // The cull alone, its items kept and dropped as `plan` keeps them, so
                        // building each `Item` is timed.
                        let start = Instant::now();
                        let culled: Vec<_> = frame::cull_moved(
                            &scene,
                            view.camera,
                            view.viewport,
                            (0.0, 0.0),
                            |_| false,
                        )
                        .collect();
                        std::hint::black_box(culled);
                        t[7].push(ms(start));
                        // `build`'s cached route under the unchanged key, labels left out. The
                        // corner is not the build column's, so a cut fill is stroked again.
                        let start = Instant::now();
                        outlines.begin(Key::new(scene.generation(), view.camera.zoom, scale));
                        for (p, e, index, set) in painting() {
                            let corner = (0.0, 1.0);
                            let path = set_path(
                                &mut outlines,
                                &mut cuts,
                                p,
                                culls,
                                index,
                                set,
                                e,
                                view,
                                corner,
                            );
                            std::hint::black_box(path);
                        }
                        t[8].push(ms(start));
                        // The re-key frame as prepaint runs it: `missed` alternates the key, so
                        // each frame drops what is held and paints every set by the direct route.
                        let start = Instant::now();
                        rekeyed.begin(Key::new(scene.generation(), missed.camera.zoom, scale));
                        for (p, e, index, set) in painting() {
                            let path = set_path(
                                &mut rekeyed,
                                &mut cuts,
                                p,
                                culls,
                                index,
                                set,
                                e,
                                missed,
                                (0.0, 0.0),
                            );
                            std::hint::black_box(path);
                        }
                        t[9].push(ms(start));
                        assert_eq!(
                            (rekeyed.len(), rekeyed.traces()),
                            (0, 0),
                            "a re-key frame traces and holds nothing"
                        );
                        let dots = planned
                            .iter()
                            .filter(|p| matches!(p.grant.detail, Detail::Dot))
                            .count();
                        counts = [planned.len(), dots, binned.len(), curves.len(), ink_curves];
                    }
                    let phases: Vec<String> = t
                        .into_iter()
                        .map(spread)
                        .map(|(median, max)| format!("{median:.2} [{max:.2}]"))
                        .collect();
                    let [items, dots, paths, curves, ink_curves] = counts;
                    let entries = warm.len();
                    let records = warm.records();
                    println!(
                        "PHASE {name} {at} x{scale} | {items} {dots} {paths} {curves} {ink_curves} \
                         {entries} {records} | {}",
                        phases.join(" ")
                    );
                    // Subpaths per set over the whole board at this view, for the record memory bound.
                    let mut subpaths = Vec::new();
                    let mut parts = Vec::new();
                    for v in full.visible(full.bounds().unwrap()) {
                        let Some(e) = board.get(v.id) else { continue };
                        for set in v.geometry.rough.iter().chain(&v.geometry.outline) {
                            parts.clear();
                            shape_parts(
                                set,
                                v.geometry.spine.as_ref(),
                                &e.stroke,
                                v.origin,
                                view,
                                &mut parts,
                                &mut Vec::new(),
                            );
                            subpaths.push(parts.len() as f64);
                        }
                    }
                    let total: f64 = subpaths.iter().sum();
                    let sets = subpaths.len();
                    let (median, max) = if sets == 0 {
                        (0.0, 0.0)
                    } else {
                        spread(subpaths)
                    };
                    println!(
                        "SUBPATHS {name} {at} x{scale} | sets {sets} median {median} max {max} records {total} \
                         record-bytes {} entry-bytes {}",
                        std::mem::size_of::<Record>(),
                        std::mem::size_of::<Entry>()
                    );
                    // What the plan grants at this view, and for each culled set its whole-box
                    // shade beside the union price it was granted at.
                    let planned = plan_built(&scene, board, view, &mut warm, &mut fills).0;
                    let dots = planned
                        .iter()
                        .filter(|p| matches!(p.grant.detail, Detail::Dot))
                        .count();
                    let granted: u64 = planned.iter().map(granted_shade).sum();
                    println!("GRANT {name} {at} x{scale} | dots {dots} shade {granted}");
                    let clip = clip_of(view);
                    let (mut culled, mut whole, mut union) = (0_usize, 0_u64, 0_u64);
                    for p in &planned {
                        let priced = match p.grant.detail {
                            Detail::Full => &p.rough,
                            Detail::Simple => &p.simple,
                            Detail::Dot | _ => continue,
                        };
                        let e = board.get(p.item.id).unwrap();
                        let spine = p.v.geometry.spine.as_ref();
                        for (set, priced) in p.sets().zip(priced) {
                            if priced.culled == Culled::WHOLE {
                                continue;
                            }
                            let sh = shape(set, spine, &e.stroke, p.v.origin, view);
                            let l1 = sh.l1 * (1.0 + L1_EPS);
                            culled += 1;
                            whole += path_cost_near(sh.curves, sh.bounds, l1, clip).shade;
                            union += priced.shade;
                        }
                    }
                    println!(
                        "SHADE {name} {at} x{scale} | culled-sets {culled} whole {whole} union {union}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_frame_paints_direct_under_a_new_key_and_cached_once_it_holds() {
        let board = grid("grid-1000.board");
        let scene = Scene::build(&board, &MEASURE);
        let mut view = fitted(&scene);
        let start = view.camera.origin;
        let (mut prices, mut outlines) = (PriceCache::default(), OutlineCache::default());
        let corner = (8.0, 40.0);
        let (zoom, mut later_full) = (view.camera.zoom, 0);
        // New key, admission, exact repeat, zoom step (new key), admission, pan hit. The
        // zoomed frames paint Full items with more than one set, so list and index matter.
        let frames = [
            (0.0, 1.0),
            (0.37, 1.0),
            (0.37, 1.0),
            (0.0, 3.0),
            (40.0, 3.0),
            (0.37, 3.0),
        ];
        let (mut last_key, mut held) = (None, HashSet::<Slot>::new());
        for (frame, (pan, times)) in frames.into_iter().enumerate() {
            let origin = (start.0 + pan / (zoom * view.scale), start.1);
            view.camera = Camera::new(origin, zoom * times);
            let planned = plan(&scene, &board, view, None, &BTreeSet::new(), &mut prices);
            let key = Key::new(scene.generation(), view.camera.zoom, view.scale);
            let settled = last_key == Some(key);
            assert_eq!(
                settled,
                matches!(frame, 1 | 2 | 4 | 5),
                "frame {frame}'s key"
            );
            last_key = Some(key);
            outlines.begin(key);
            let (traces, builds) = (outlines.traces(), outlines.builds());
            let mut slots = HashSet::new();
            for p in &planned {
                let e = board.get(p.item.id).unwrap();
                let spine = p.v.geometry.spine.as_ref();
                for (index, set) in p.sets().enumerate() {
                    later_full += usize::from(index > 0 && p.grant.detail == Detail::Full);
                    let kept = p.kept(prices.culls(), index);
                    // A set with nothing kept paints no path, so it takes no slot.
                    if !kept.is_some_and(<[u32]>::is_empty) {
                        slots.insert(p.slot(index).unwrap());
                    }
                    let culls = prices.culls();
                    let got = cached_path(&mut outlines, p, culls, index, set, e, view, corner);
                    let (camera, scale) = (view.camera, view.scale);
                    let want = if settled {
                        placed_parts(
                            set, spine, &e.stroke, p.v.origin, camera, corner, scale, kept,
                        )
                    } else {
                        path_kept(
                            set,
                            spine,
                            &e.stroke,
                            p.v.origin,
                            camera,
                            corner,
                            scale,
                            kept,
                            None,
                            dash_at(set, spine, &e.stroke, p.v.origin, camera, scale),
                        )
                    };
                    assert_eq!(
                        format!("{got:?}"),
                        format!("{want:?}"),
                        "frame {frame}: {} {:?}",
                        p.item.id,
                        set.kind
                    );
                }
            }
            assert!(!slots.is_empty(), "frame {frame} paints");
            let traced = outlines.traces() - traces;
            let built = outlines.builds() - builds;
            let want = match frame {
                0 | 2 | 3 => (0, 0),
                1 | 4 => (slots.len(), slots.len()),
                _ => (slots.difference(&held).count(), slots.len()),
            };
            assert_eq!((traced, built), want, "frame {frame}: traces and builds");
            if !settled {
                assert_eq!(outlines.len(), 0, "frame {frame} holds nothing");
            }
            held = slots;
        }
        assert!(later_full > 0, "the zoomed frames paint a second Full set");
    }

    #[test]
    fn the_records_cover_the_set_box_bit_for_bit_and_count_its_subpaths() {
        let boards = [
            ("grid-1000", grid("grid-1000.board")),
            ("limits", limits_board()),
            ("extremes", extremes_board()),
            ("stacked", three_of(&stacked_hachure_board())),
        ];
        let bits = |r: Rect| [r.x0, r.y0, r.x1, r.y1].map(f64::to_bits);
        for (name, board) in &boards {
            let scene = Scene::build(board, &MEASURE);
            for at in [FIT, ZOOM, ZOOM_ON_ELEMENT] {
                let view = (at.1)(&scene);
                let zoom = view.camera.zoom;
                for v in scene.visible(view.camera.view(view.viewport)) {
                    let e = board.get(v.id).unwrap();
                    let spine = v.geometry.spine.as_ref();
                    let (sx, sy) = view.camera.to_screen(v.origin);
                    let anchor = (sx * view.scale, sy * view.scale);
                    for set in v.geometry.rough.iter().chain(&v.geometry.outline) {
                        let mut parts = Vec::new();
                        let whole = shape_parts(
                            set,
                            spine,
                            &e.stroke,
                            v.origin,
                            view,
                            &mut parts,
                            &mut Vec::new(),
                        );
                        assert_eq!(
                            whole,
                            shape(set, spine, &e.stroke, v.origin, view),
                            "{name} {}: one walk, today's whole",
                            v.id
                        );
                        let (drawn, _, painted) =
                            painted_ops(set, spine, &e.stroke, v.origin, zoom);
                        let filled = !matches!(painted, Paint::Stroke { .. });
                        let step = thin_step_of(set, &e.stroke, zoom, view.scale);
                        let segs =
                            trace(paint::thinned(drawn.ops(), step), filled, zoom, view.scale);
                        let traced = segs
                            .iter()
                            .enumerate()
                            .filter(|(i, s)| *i == 0 || matches!(s, Seg::Move(..)))
                            .count();
                        assert_eq!(
                            parts.len(),
                            traced,
                            "{name} {} {:?}: one record per traced subpath",
                            v.id,
                            set.kind
                        );
                        let union = parts
                            .iter()
                            .map(|p| Record::new(p.curves, p.bounds, p.l1, anchor, 0).rel())
                            .reduce(|a, b| {
                                Rect::new(
                                    a.x0.min(b.x0),
                                    a.y0.min(b.y0),
                                    a.x1.max(b.x1),
                                    a.y1.max(b.y1),
                                )
                            });
                        if let Some(u) = union {
                            let rel =
                                Entry::new(whole.curves, whole.bounds, whole.l1, anchor).rel();
                            assert_eq!(
                                bits(u),
                                bits(rel),
                                "{name} {} {:?} at {}",
                                v.id,
                                set.kind,
                                at.0
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_price_is_plain_data_of_32_bytes_whose_whole_marker_is_not_an_empty_cull() {
        fn copy<T: Copy>(_: &T) {}
        let whole = Priced {
            bytes: 1,
            shade: 2,
            culled: Culled::WHOLE,
            dash: [0.0; 2],
        };
        copy(&whole);
        assert_eq!(size_of::<Priced>(), 32);
        assert_eq!(whole.pattern(), None, "a zero pattern strokes undashed");
        let dashed = Priced {
            dash: [12.0, 15.0],
            ..whole
        };
        assert_eq!(dashed.pattern(), Some([12.0, 15.0]));
        let mut culls = Culls::default();
        let nothing = culls.push(&[], &[]);
        assert_ne!(
            nothing,
            Culled::WHOLE,
            "a set culled to nothing is not one that paints whole"
        );
        assert_eq!(culls.kept(nothing), Some(&[][..]));
        assert_eq!(culls.starts(nothing), Some(&[][..]));
        assert_eq!(culls.kept(Culled::WHOLE), None);
        let two = culls.push(&[3, 7], &[0, 40]);
        assert_eq!(culls.kept(two), Some(&[3, 7][..]));
        assert_eq!(culls.starts(two), Some(&[0, 40][..]));
    }

    /// One priced set's (rank, index, kept, starts).
    type KeptRow = (u32, usize, Option<Vec<u32>>, Option<Vec<u32>>);

    /// Each priced set's (rank, index, kept, starts) in paint order.
    fn kept_lists(planned: &[Planned<'_>], culls: &Culls) -> Vec<KeptRow> {
        planned
            .iter()
            .flat_map(|p| {
                (0..p.sets().count()).map(move |i| {
                    (
                        p.v.rank,
                        i,
                        p.kept(culls, i).map(<[u32]>::to_vec),
                        p.starts(culls, i).map(<[u32]>::to_vec),
                    )
                })
            })
            .collect()
    }

    #[test]
    fn one_culls_table_serves_the_frame_and_keeps_its_capacity() {
        let board = extremes_board();
        let scene = Scene::build(&board, &MEASURE);
        let view = at_max_zoom(&scene);
        let mut prices = PriceCache::default();
        let planned = plan(&scene, &board, view, None, &BTreeSet::new(), &mut prices);
        let culls = prices.culls();
        // `simple` copies outline prices, so one item's run can appear twice; dedup by item.
        let mut runs: Vec<(u32, u32, u32)> = planned
            .iter()
            .flat_map(|p| {
                p.rough
                    .iter()
                    .chain(&p.simple)
                    .filter_map(move |c| culls.span(c.culled).map(|(at, len)| (at, len, p.v.rank)))
            })
            .collect();
        runs.sort_unstable();
        runs.dedup();
        assert!(!runs.is_empty(), "extremes at zoom 30 culls");
        for w in runs.windows(2) {
            let ((at, len, a), (next, _, b)) = (w[0], w[1]);
            assert!(at + len <= next, "runs of items {a} and {b} overlap");
        }
        let end = runs.iter().map(|&(at, len, _)| at + len).max().unwrap();
        assert!(
            end as usize <= culls.entries(),
            "every run lies in the one table"
        );
        let held = culls.capacity();
        assert!(held > 0);
        // Hiding every item plans an empty frame on the same cache.
        let all: BTreeSet<placemat_core::board::ElementId> = scene
            .visible(view.camera.view(view.viewport))
            .map(|v| v.id.clone())
            .collect();
        assert!(plan(&scene, &board, view, None, &all, &mut prices).is_empty());
        assert_eq!(
            prices.culls().entries(),
            0,
            "a new frame starts the table empty"
        );
        assert_eq!(prices.culls().capacity(), held, "and keeps its buffers");
    }

    #[test]
    fn kept_lists_and_starts_read_back_the_same_on_a_fill_frame_and_a_hit_frame() {
        for (name, board, at) in [
            ("extremes", extremes_board(), ZOOM),
            ("limits", limits_board(), ZOOM_ON_ELEMENT),
        ] {
            let scene = Scene::build(&board, &MEASURE);
            let view = (at.1)(&scene);
            let mut prices = PriceCache::default();
            let fill = kept_lists(
                &plan(&scene, &board, view, None, &BTreeSet::new(), &mut prices),
                prices.culls(),
            );
            let hit = kept_lists(
                &plan(&scene, &board, view, None, &BTreeSet::new(), &mut prices),
                prices.culls(),
            );
            assert_eq!(
                fill, hit,
                "{name}: a hit frame keeps what the fill frame kept"
            );
            let culled: Vec<_> = fill.iter().filter(|(.., k, _)| k.is_some()).collect();
            assert!(!culled.is_empty(), "{name} culls some set");
            for (rank, i, kept, starts) in culled {
                let (kept, starts) = (kept.as_ref().unwrap(), starts.as_ref().unwrap());
                assert_eq!(
                    kept.len(),
                    starts.len(),
                    "{name} {rank}/{i}: one start per kept subpath"
                );
                assert!(
                    kept.windows(2).all(|w| w[0] < w[1]),
                    "{name} {rank}/{i}: kept ascends"
                );
                assert!(
                    starts.windows(2).all(|w| w[0] < w[1]),
                    "{name} {rank}/{i}: starts ascend"
                );
            }
        }
    }

    #[test]
    fn only_a_set_reaching_past_the_canvas_gets_a_kept_list() {
        let kept_lists = |board: &Board, at: fn(&Scene) -> View| -> Vec<Option<Vec<u32>>> {
            let scene = Scene::build(board, &MEASURE);
            let mut prices = PriceCache::default();
            let planned = plan(
                &scene,
                board,
                at(&scene),
                None,
                &BTreeSet::new(),
                &mut prices,
            );
            planned
                .iter()
                .flat_map(|p| p.rough.iter().chain(&p.simple))
                .map(|c| prices.culls().kept(c.culled).map(<[u32]>::to_vec))
                .collect()
        };
        assert!(
            kept_lists(&grid("grid-1000.board"), fitted)
                .iter()
                .all(Option::is_none),
            "at fit every set lies inside"
        );
        let extremes = kept_lists(&extremes_board(), at_max_zoom);
        assert!(
            extremes.iter().any(Option::is_some),
            "extremes at zoom 30 culls"
        );
    }

    #[test]
    fn a_set_culled_to_nothing_bins_no_visible_tile_unculled() {
        type Case = (&'static str, Board, fn(&Scene) -> View);
        let cases: [Case; 2] = [
            (
                "limits zoom 30 on element",
                limits_board(),
                on_first_element,
            ),
            ("extremes zoom 30", extremes_board(), at_max_zoom),
        ];
        for (name, board, at) in &cases {
            let scene = Scene::build(board, &MEASURE);
            for scale in [1.0, 2.0] {
                let mut view = at(&scene);
                view.scale = scale;
                let mut prices = PriceCache::default();
                let planned = plan(&scene, board, view, None, &BTreeSet::new(), &mut prices);
                let culls = prices.culls();
                let clip = ContentMask {
                    bounds: Bounds::new(
                        point(px(0.0), px(0.0)),
                        size(px(view.viewport.0 as f32), px(view.viewport.1 as f32)),
                    ),
                };
                let mut empty = 0;
                for p in &planned {
                    let e = board.get(p.item.id).unwrap();
                    let spine = p.v.geometry.spine.as_ref();
                    let alone = price_whole(p, board, view, &mut PriceCache::default());
                    let (rough, rough_culls) = alone
                        .as_ref()
                        .map_or((&p.rough, culls), |(rough, culls)| (rough, culls));
                    // Every set's price beside its table, whatever detail the item was granted.
                    let rough = p.v.geometry.rough.iter().zip(rough);
                    let rough = rough.map(|(s, c)| (s, c, rough_culls));
                    let outline =
                        p.v.geometry
                            .outline
                            .iter()
                            .filter(|s| paint::simple_paints(s.kind));
                    let simple = outline.zip(&p.simple).map(|(s, c)| (s, c, culls));
                    for (set, priced, culls) in rough.chain(simple) {
                        if !culls.kept(priced.culled).is_some_and(<[u32]>::is_empty) {
                            continue;
                        }
                        empty += 1;
                        let Some(path) = path_of(
                            set,
                            spine,
                            &e.stroke,
                            p.v.origin,
                            view.camera,
                            (0.0, 0.0),
                            scale,
                        ) else {
                            continue;
                        };
                        let ink = Background::from(Rgba::default());
                        let tiles = PaintedPath::new(path, scale as f32, clip, ink).tile_count();
                        assert_eq!(
                            tiles, 0,
                            "{name} x{scale}: {} {:?} is culled to nothing but bins {tiles} visible tiles",
                            p.item.id, set.kind
                        );
                    }
                }
                assert!(empty > 0, "{name} x{scale}: some set is culled to nothing");
            }
        }
    }

    #[test]
    fn the_outline_cache_leaves_every_price_and_grant_alone() {
        let board = grid("grid-1000.board");
        let scene = Scene::build(&board, &MEASURE);
        let mut view = fitted(&scene);
        let (mut prices, mut outlines) = (PriceCache::default(), OutlineCache::default());
        let summary = |ps: &[Planned<'_>]| -> Vec<_> {
            ps.iter()
                .map(|p| (p.cost, p.grant, p.rough.clone(), p.simple.clone()))
                .collect()
        };
        for pan in [0.0, 0.37] {
            view.camera.origin.0 += pan / (view.camera.zoom * view.scale);
            let planned = plan(&scene, &board, view, None, &BTreeSet::new(), &mut prices);
            outlines.begin(Key::new(scene.generation(), view.camera.zoom, view.scale));
            for p in &planned {
                let e = board.get(p.item.id).unwrap();
                for (index, set) in p.sets().enumerate() {
                    let culls = prices.culls();
                    cached_path(&mut outlines, p, culls, index, set, e, view, (0.0, 0.0));
                }
            }
            let again = plan(&scene, &board, view, None, &BTreeSet::new(), &mut prices);
            let alone = plan(
                &scene,
                &board,
                view,
                None,
                &BTreeSet::new(),
                &mut PriceCache::default(),
            );
            assert_eq!(
                summary(&again),
                summary(&alone),
                "pan {pan}: a warm cache prices as a cold one"
            );
            assert_eq!(
                summary(&planned),
                summary(&alone),
                "pan {pan}: painting changed no price"
            );
        }
    }

    fn colours() -> (Hsla, TagColours) {
        let hsla = |r, g, b| Hsla::from(paint::rgba(Colour::rgb(r, g, b)));
        let tags = TagColours {
            fg: hsla(0xa1, 0xa1, 0xaa),
            bg: hsla(0x14, 0x14, 0x18),
        };
        (hsla(0xe0, 0x31, 0x31), tags)
    }

    fn spans(runs: &[TextRun]) -> Vec<(usize, Hsla, Option<Hsla>)> {
        runs.iter()
            .map(|r| (r.len, r.color, r.background_color))
            .collect()
    }

    #[test]
    fn a_label_line_shapes_each_tag_as_a_muted_run_on_a_background() {
        let (ink, tags) = colours();
        let line = LabelLine::new("ab\u{202E}\u{202E}c");
        let runs = label_runs(&line, ink, tags, PLAIN_FACE);
        assert_eq!(
            spans(&runs),
            [
                (2, ink, None),
                (8, tags.fg, Some(tags.bg)),
                (8, tags.fg, Some(tags.bg)),
                (1, ink, None),
            ]
        );
        assert_eq!(runs.iter().map(|r| r.len).sum::<usize>(), line.text.len());
    }

    #[test]
    fn an_empty_or_plain_line_is_one_run() {
        let (ink, tags) = colours();
        assert_eq!(
            spans(&label_runs(&LabelLine::new(""), ink, tags, PLAIN_FACE)),
            [(0, ink, None)]
        );
        assert_eq!(
            spans(&label_runs(&LabelLine::new("abc"), ink, tags, PLAIN_FACE)),
            [(3, ink, None)]
        );
        let only = label_runs(&LabelLine::new("\u{7}"), ink, tags, PLAIN_FACE);
        assert_eq!(spans(&only), [(8, tags.fg, Some(tags.bg))]);
    }

    #[test]
    fn a_label_line_runs_in_the_face_it_is_given() {
        let (ink, tags) = colours();
        let runs = label_runs(&LabelLine::new("ab\u{202E}c"), ink, tags, HAND_FACE);
        let hand = gpui_kit::font(HAND_FACE).family;
        assert!(runs.iter().all(|r| r.font.family == hand), "{runs:?}");
    }

    #[test]
    fn a_dot_paints_its_shown_stroke_colour_in_dark() {
        let board = limits_board();
        let scene = Scene::build(&board, &MEASURE);
        let view = View {
            appearance: Appearance::Dark,
            ..fitted(&scene)
        };
        let planned = plan(
            &scene,
            &board,
            view,
            None,
            &BTreeSet::new(),
            &mut PriceCache::default(),
        );
        let (p, stroke) = planned
            .iter()
            .filter(|p| p.grant.detail == Detail::Dot)
            .map(|p| (p, board.get(p.v.id).unwrap().stroke))
            .find(|(_, s)| s.colour.shown(Appearance::Dark) != s.colour)
            .expect("the limits board at fit dots an item whose colour dark mode changes");
        let corner = (3.0, 5.0);
        let Draw::Dot(at, colour) = dot(p, &stroke, view, corner) else {
            panic!("a dot grant paints a dot");
        };
        assert_eq!(colour, paint::rgba(stroke.colour.shown(Appearance::Dark)));
        assert_ne!(colour, paint::rgba(stroke.colour));
        let (x, y) = (
            corner.0 + ((p.item.screen.x0 + p.item.screen.x1) / 2.0) as f32,
            corner.1 + ((p.item.screen.y0 + p.item.screen.y1) / 2.0) as f32,
        );
        let centred = Bounds::new(
            point(px(x - DOT_PX / 2.0), px(y - DOT_PX / 2.0)),
            size(px(DOT_PX), px(DOT_PX)),
        );
        assert_eq!(at, centred);
    }

    #[test]
    fn the_kit_theme_mode_picks_the_board_appearance() {
        assert_eq!(appearance(ThemeMode::Light), Appearance::Light);
        assert_eq!(appearance(ThemeMode::Dark), Appearance::Dark);
    }

    /// The `background` colour of the shipped theme in `mode` ("light" or "dark").
    fn theme_background(mode: &str) -> Rgba {
        let from = THEME_JSON.find(&format!("\"mode\": \"{mode}\"")).unwrap();
        let key = "\"background\": \"#";
        let at = from + THEME_JSON[from..].find(key).unwrap() + key.len();
        let hex = u32::from_str_radix(&THEME_JSON[at..at + 6], 16).unwrap();
        gpui_kit::rgb(hex)
    }

    /// The WCAG 2 contrast ratio between two opaque colours.
    fn contrast(a: Rgba, b: Rgba) -> f32 {
        let lum = |c: Rgba| {
            let lin = |v: f32| {
                if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
        };
        let (hi, lo) = (lum(a).max(lum(b)), lum(a).min(lum(b)));
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn the_selection_colour_clears_three_to_one_on_each_canvas() {
        for (a, mode) in [(Appearance::Light, "light"), (Appearance::Dark, "dark")] {
            let c = selection_colour(a).to_rgb();
            let ratio = contrast(c, theme_background(mode));
            assert!(ratio >= 3.0, "{mode}: {ratio:.2}:1 against the canvas");
        }
        let black_ink = gpui_kit::rgb(0x1e1e1e);
        let ratio = contrast(selection_colour(Appearance::Light).to_rgb(), black_ink);
        assert!(ratio >= 3.0, "light: {ratio:.2}:1 against black ink");
    }

    #[test]
    fn the_selection_colour_is_brighter_green_in_light_and_the_primary_teal_in_dark() {
        assert_eq!(
            selection_colour(Appearance::Light),
            Hsla::from(gpui_kit::rgb(0x099268))
        );
        assert_eq!(
            selection_colour(Appearance::Dark),
            Hsla::from(gpui_kit::rgb(0x20c997))
        );
    }

    fn placed(id: &placemat_core::board::ElementId, screen: Rect) -> Item<'_> {
        Item {
            id,
            rank: 0,
            screen,
            detail: Detail::Full,
        }
    }

    #[test]
    fn each_selected_item_is_outlined_five_pixels_out_from_its_screen_box() {
        let [a, b] = ["a", "b"].map(|id| placemat_core::board::ElementId::new(id).unwrap());
        let items = [
            placed(&a, Rect::new(10.0, 20.0, 110.0, 70.0)),
            placed(&b, Rect::new(200.0, 20.0, 300.0, 70.0)),
        ];
        let selection: Selection = [b.clone()].into_iter().collect();
        let camera = Camera::new((0.0, 0.0), 1.0);
        let (outlines, marquee) = overlay(&items, &selection, None, None, camera, (5.0, 7.0));
        let want = Bounds::new(point(px(200.0), px(22.0)), size(px(110.0), px(60.0)));
        assert_eq!(outlines, [want]);
        assert_eq!(marquee, None);
    }

    #[test]
    fn a_focus_outline_replaces_its_items_scene_outline_one_pixel_wider() {
        use crate::viewer::handles::Focus;
        let [a, b] = ["a", "b"].map(|id| placemat_core::board::ElementId::new(id).unwrap());
        let items = [
            placed(&a, Rect::new(10.0, 20.0, 110.0, 70.0)),
            placed(&b, Rect::new(200.0, 20.0, 300.0, 70.0)),
        ];
        let selection: Selection = [a.clone()].into_iter().collect();
        let focus = Focus {
            id: a.clone(),
            outline: Some(Rect::new(12.0, 22.0, 108.0, 68.0)),
            squares: Vec::new(),
        };
        let camera = Camera::new((0.0, 0.0), 1.0);
        let (outlines, _) = overlay(&items, &selection, Some(&focus), None, camera, (5.0, 7.0));
        let want = Bounds::new(point(px(16.0), px(28.0)), size(px(98.0), px(48.0)));
        assert_eq!(outlines, [want]);
    }

    #[test]
    fn the_marquee_maps_through_the_camera_onto_the_canvas() {
        let camera = Camera::new((100.0, 50.0), 2.0);
        let area = Rect::new(110.0, 60.0, 160.0, 90.0);
        let (outlines, marquee) = overlay(
            &[],
            &Selection::default(),
            None,
            Some(area),
            camera,
            (5.0, 7.0),
        );
        assert!(outlines.is_empty());
        let want = Bounds::new(point(px(25.0), px(27.0)), size(px(100.0), px(60.0)));
        assert_eq!(marquee, Some(want));
    }

    #[test]
    fn a_draft_rectangle_paints_its_rough_strokes() {
        use placemat_core::board::{
            Board, Boxed, Element, ElementId, Kind, Point, Seed, Size, ZKey,
        };
        let e = Element::new(
            ElementId::new("d").unwrap(),
            Seed::new(3).unwrap(),
            ZKey::new("a1").unwrap(),
            Kind::Rect(Boxed::new(Point::new(0, 0), Size::new(100, 50))),
        );
        let mut board = Board::new();
        board.insert(e.clone()).unwrap();
        let view = fitted(&Scene::build(&board, &MEASURE));
        let draft = Scene::draft(&e, &Board::new(), &MEASURE);
        let draws = preview_draws(&e, &draft, view);
        assert!(!draws.is_empty());
        assert!(draws.len() <= draft.geometry.rough.len());
        assert!(draws.iter().all(|d| matches!(d, Draw::Path(..))));
    }

    #[test]
    fn the_hidden_elements_are_culled_out_of_the_frame() {
        use placemat_core::board::{
            Board, Boxed, Element, ElementId, Kind, Point, Seed, Size, ZKey,
        };
        let boxed = |id: &str, z: &str, x: i32| {
            Element::new(
                ElementId::new(id).unwrap(),
                Seed::new(1).unwrap(),
                ZKey::new(z).unwrap(),
                Kind::Rect(Boxed::new(Point::new(x, 0), Size::new(100, 50))),
            )
        };
        let mut board = Board::new();
        board.insert(boxed("a", "a1", 0)).unwrap();
        board.insert(boxed("b", "a2", 200)).unwrap();
        board.insert(boxed("c", "a3", 400)).unwrap();
        let scene = Scene::build(&board, &MEASURE);
        let view = fitted(&scene);
        let ids = |hidden: &[&str]| -> Vec<String> {
            let hidden: BTreeSet<ElementId> =
                hidden.iter().map(|i| ElementId::new(i).unwrap()).collect();
            plan(
                &scene,
                &board,
                view,
                None,
                &hidden,
                &mut PriceCache::default(),
            )
            .iter()
            .map(|p| p.item.id.as_str().to_owned())
            .collect()
        };
        assert_eq!(ids(&[]), ["a", "b", "c"]);
        assert_eq!(ids(&["a"]), ["b", "c"]);
        assert_eq!(ids(&["a", "c"]), ["b"]);
    }

    #[test]
    fn the_bind_hint_boxes_its_target_four_pixels_out_and_skips_an_unpainted_one() {
        let [a, b] = ["a", "b"].map(|id| placemat_core::board::ElementId::new(id).unwrap());
        let items = [
            placed(&a, Rect::new(10.0, 20.0, 110.0, 70.0)),
            placed(&b, Rect::new(200.0, 20.0, 300.0, 70.0)),
        ];
        assert_eq!(
            hint_box(&items, &b),
            Some(Rect::new(196.0, 16.0, 304.0, 74.0))
        );
        let gone = placemat_core::board::ElementId::new("gone").unwrap();
        assert_eq!(
            hint_box(&items, &gone),
            None,
            "a culled target shows no hint"
        );
    }

    #[test]
    fn aligned_x_places_a_line_within_the_widest() {
        let (origin, width, line) = (px(10.), px(100.), px(40.));
        assert_eq!(aligned_x(origin, TextAlign::Left, width, line), px(10.));
        assert_eq!(aligned_x(origin, TextAlign::Center, width, line), px(40.));
        assert_eq!(aligned_x(origin, TextAlign::Right, width, line), px(70.));
    }

    /// Two laid lines, 10 and 50 wide, with no decorations.
    fn short_then_long() -> Vec<Row> {
        vec![laid_out(0, 10.), laid_out(1, 50.)]
    }

    fn laid_out(row: usize, width: f32) -> Row {
        let layout = LineLayout {
            width: px(width),
            ..LineLayout::default()
        };
        Row {
            row,
            layout,
            decorations: Vec::new(),
        }
    }

    fn origins(lines: &[TextLine]) -> Vec<(f32, f32)> {
        lines
            .iter()
            .map(|l| (f32::from(l.origin.x), f32::from(l.origin.y)))
            .collect()
    }

    #[test]
    fn placing_shifts_each_aligned_line_to_where_it_starts() {
        let top_left = point(px(5.), px(7.));
        let within = px(50.);
        let right = place(
            short_then_long(),
            within,
            top_left,
            px(12.),
            TextAlign::Right,
        );
        assert_eq!(origins(&right), [(45., 7.), (5., 19.)]);
        let centred = place(
            short_then_long(),
            within,
            top_left,
            px(12.),
            TextAlign::Center,
        );
        assert_eq!(origins(&centred), [(25., 7.), (5., 19.)]);
    }

    #[test]
    fn placing_leaves_left_aligned_and_full_width_lines_at_the_corner() {
        let top_left = point(px(5.), px(7.));
        let within = px(50.);
        let left = place(
            short_then_long(),
            within,
            top_left,
            px(12.),
            TextAlign::Left,
        );
        assert_eq!(origins(&left), [(5., 7.), (5., 19.)]);
        for align in [TextAlign::Left, TextAlign::Center, TextAlign::Right] {
            let full = vec![laid_out(0, 50.)];
            let one = place(full, within, top_left, px(12.), align);
            assert_eq!(origins(&one), [(5., 7.)]);
        }
    }

    #[test]
    fn placing_aligns_within_the_laid_out_width_not_the_painted_one() {
        let top_left = point(px(5.), px(7.));
        let at = |within: f32, align| {
            let lines = place(short_then_long(), px(within), top_left, px(12.), align);
            origins(&lines).iter().map(|o| o.0).collect::<Vec<_>>()
        };
        // Painted 50 wide in a block laid out 90 wide, then in one laid out 30 wide.
        assert_eq!(at(90., TextAlign::Center), [45., 25.]);
        assert_eq!(at(90., TextAlign::Right), [85., 45.]);
        assert_eq!(at(90., TextAlign::Left), [5., 5.]);
        assert_eq!(at(30., TextAlign::Center), [15., -5.]);
    }

    /// A line of glyphs 10 px apart from x = 0, grouped into runs, each glyph with the source
    /// byte index given, in paint order.
    fn glyph_runs(runs: &[&[usize]]) -> LineLayout {
        use gpui_kit::{FontId, GlyphId, ShapedGlyph, ShapedRun};
        let mut n = 0;
        let runs: Vec<ShapedRun> = runs
            .iter()
            .enumerate()
            .map(|(font, indices)| ShapedRun {
                font_id: FontId(font),
                glyphs: indices
                    .iter()
                    .map(|&index| {
                        let x = 10.0 * n as f32;
                        n += 1;
                        ShapedGlyph {
                            id: GlyphId(0),
                            position: point(px(x), px(0.)),
                            index,
                            is_emoji: false,
                        }
                    })
                    .collect(),
            })
            .collect();
        LineLayout {
            width: px(10.0 * n as f32),
            runs,
            len: n,
            ..LineLayout::default()
        }
    }

    #[test]
    #[expect(
        clippy::single_range_in_vec_init,
        reason = "the ranges under test are literal, and often there is one"
    )]
    fn a_range_becomes_the_span_under_its_glyphs() {
        let line = glyph_runs(&[&[0, 1, 2, 3, 4]]);
        assert_eq!(mark_spans(&line, "", &[1..3], 8), [(px(10.), px(20.))]);
        assert_eq!(mark_spans(&line, "", &[3..5], 8), [(px(30.), px(20.))]);
        assert_eq!(
            mark_spans(&line, "", &[0..1, 3..4], 8),
            [(px(0.), px(10.)), (px(30.), px(10.))]
        );
        assert!(mark_spans(&line, "", &[], 8).is_empty());
        assert!(mark_spans(&LineLayout::default(), "", &[0..4], 8).is_empty());
    }

    #[test]
    #[expect(
        clippy::single_range_in_vec_init,
        reason = "the ranges under test are literal, and often there is one"
    )]
    fn a_range_split_by_a_right_to_left_run_is_two_spans_and_the_cap_drops_the_excess() {
        // Indices 2..6 paint right to left, so the range 1..4 is glyph 1 and, apart, glyphs 3, 2.
        let line = glyph_runs(&[&[0, 1, 5, 4, 3, 2]]);
        let both = [(px(10.), px(10.)), (px(40.), px(20.))];
        assert_eq!(mark_spans(&line, "", &[1..4], 8), both);
        assert_eq!(mark_spans(&line, "", &[1..4], 2), both);
        assert_eq!(mark_spans(&line, "", &[1..4], 1), [(px(10.), px(10.))]);
        assert!(mark_spans(&line, "", &[1..4], 0).is_empty());
    }

    #[test]
    #[expect(
        clippy::single_range_in_vec_init,
        reason = "the ranges under test are literal, and often there is one"
    )]
    fn a_word_shaped_in_several_runs_is_one_span() {
        let line = glyph_runs(&[&[0], &[1, 3], &[4]]);
        assert_eq!(mark_spans(&line, "", &[0..5], 8), [(px(0.), px(40.))]);
    }

    #[test]
    fn spans_never_outnumber_the_marked_chars() {
        let line = glyph_runs(&[&[0, 1, 2, 3, 4]]);
        let ranges = [0..1, 2..3, 4..5];
        assert_eq!(mark_spans(&line, "", &ranges, 3).len(), 3);
    }

    /// A line `width` wide of one run whose glyphs arrive in the order given, each `(x, index)`:
    /// its left edge and its source byte index.
    fn glyphs_at(width: f32, glyphs: &[(f32, usize)]) -> LineLayout {
        use gpui_kit::{FontId, GlyphId, ShapedGlyph, ShapedRun};
        let glyphs = glyphs
            .iter()
            .map(|&(x, index)| ShapedGlyph {
                id: GlyphId(0),
                position: point(px(x), px(0.)),
                index,
                is_emoji: false,
            })
            .collect();
        LineLayout {
            width: px(width),
            runs: vec![ShapedRun {
                font_id: FontId(0),
                glyphs,
            }],
            len: 0,
            ..LineLayout::default()
        }
    }

    /// "مرحبا pаypal مرحبا" as a right-to-left line shapes it: runs in source order from the
    /// right edge leftwards, the Latin and Cyrillic word rising in x inside its own run.
    const RTL_TEXT: &str = "مرحبا pаypal مرحبا";
    const RTL_GLYPHS: [(f32, usize); 18] = [
        (48., 0),
        (46., 2),
        (44., 4),
        (42., 6),
        (40., 8),
        (36., 10),
        (12., 11),
        (16., 12),
        (20., 14),
        (24., 15),
        (28., 16),
        (32., 17),
        (10., 18),
        (8., 19),
        (6., 21),
        (4., 23),
        (2., 25),
        (0., 27),
    ];

    #[test]
    #[expect(
        clippy::single_range_in_vec_init,
        reason = "the ranges under test are literal, and often there is one"
    )]
    fn a_word_on_a_right_to_left_line_is_one_span_where_it_is_drawn() {
        let line = glyphs_at(50., &RTL_GLYPHS);
        assert_eq!(
            mark_spans(&line, RTL_TEXT, &[11..18], 8),
            [(px(12.), px(24.))]
        );
    }

    #[test]
    #[expect(
        clippy::single_range_in_vec_init,
        reason = "the ranges under test are literal, and often there is one"
    )]
    fn the_order_glyphs_arrive_in_does_not_move_the_spans() {
        let mut glyphs = RTL_GLYPHS.to_vec();
        glyphs.reverse();
        let reversed = glyphs_at(50., &glyphs);
        glyphs.rotate_left(7);
        glyphs.swap(2, 11);
        let shuffled = glyphs_at(50., &glyphs);
        for line in [reversed, shuffled] {
            assert_eq!(
                mark_spans(&line, RTL_TEXT, &[11..18], 8),
                [(px(12.), px(24.))]
            );
        }
    }

    #[test]
    fn the_cap_keeps_the_leftmost_span_when_glyphs_arrive_right_to_left() {
        let line = glyphs_at(50., &[(40., 0), (30., 1), (20., 2), (10., 3), (0., 4)]);
        let ranges = [0..1, 3..4];
        assert_eq!(
            mark_spans(&line, "abcde", &ranges, 8),
            [(px(10.), px(10.)), (px(40.), px(10.))]
        );
        assert_eq!(mark_spans(&line, "abcde", &ranges, 1), [(px(10.), px(10.))]);
    }

    #[test]
    #[expect(
        clippy::single_range_in_vec_init,
        reason = "the ranges under test are literal, and often there is one"
    )]
    fn a_direction_mark_sharing_the_first_letters_x_does_not_cut_the_span() {
        // The mark has no advance and lies outside the range, on either side of the letter.
        for text in ["\u{200E}ab c", "\u{200F}ab c", "\u{061C}ab c"] {
            let a = text.len() - 4;
            let space = a + 2;
            let glyphs = [(0., 0), (0., a), (10., a + 1), (20., space), (30., a + 3)];
            let mut swapped = glyphs;
            swapped.swap(0, 1);
            for glyphs in [glyphs, swapped] {
                let line = glyphs_at(40., &glyphs);
                assert_eq!(
                    mark_spans(&line, text, &[a..space], 8),
                    [(px(0.), px(20.))],
                    "{text:?}"
                );
            }
        }
    }

    #[test]
    #[expect(
        clippy::single_range_in_vec_init,
        reason = "the ranges under test are literal, and often there is one"
    )]
    fn a_marked_glyph_of_no_advance_does_not_pull_the_span_under_an_unmarked_one() {
        // The accent trails "b" with no advance, so it sits at the space's x.
        let text = "ab\u{0301} c";
        let glyphs = [(0., 0), (10., 1), (20., 2), (20., 4), (30., 5)];
        let mut swapped = glyphs;
        swapped.swap(2, 3);
        for glyphs in [glyphs, swapped] {
            let line = glyphs_at(40., &glyphs);
            assert_eq!(mark_spans(&line, text, &[0..4], 8), [(px(0.), px(20.))]);
        }
    }

    #[test]
    #[expect(
        clippy::single_range_in_vec_init,
        reason = "the ranges under test are literal, and often there is one"
    )]
    fn a_mark_offset_into_its_base_glyph_stays_in_the_one_span() {
        let text = "ab\u{0301}c";
        let glyphs = [(0., 0), (10., 1), (13., 2), (20., 4)];
        let mut swapped = glyphs;
        swapped.swap(1, 2);
        for glyphs in [glyphs, swapped] {
            let line = glyphs_at(30., &glyphs);
            assert_eq!(mark_spans(&line, text, &[1..4], 8), [(px(10.), px(10.))]);
        }
    }

    #[test]
    fn the_wave_thickens_with_the_label_and_stays_within_its_bounds() {
        assert_eq!(mark_thickness(4.0), 1.0);
        assert_eq!(mark_thickness(14.0), 1.0);
        assert_eq!(mark_thickness(28.0), 2.0);
        assert_eq!(mark_thickness(70.0), 2.5);
    }

    #[test]
    fn a_set_paints_from_its_own_origin_exactly_at_any_distance() {
        let text = "placemat-board version=1\n\narrow \"aHead001\" {\n    from 0 0\n    seed 7\n    \
                    to 100 100\n    head start=none end=arrow\n    stroke \"#1e1e1e\" width=2 roughness=1 dash=solid\n    \
                    z \"a1\"\n}\n";
        let board = placemat_core::board::load(text.as_bytes()).unwrap().board;
        let scene = Scene::build(&board, &MEASURE);
        let v = scene.visible(scene.bounds().unwrap()).next().unwrap();
        let stroke = board.get(v.id).unwrap().stroke;
        let near = v.geometry.rough.last().unwrap().clone();
        assert_eq!(near.kind, SetKind::Undashed, "the end head is the last set");
        // The same head moved 2^25 units: the farthest a free end reaches.
        let far_by = (33_554_432.0, -33_554_432.0);
        let mut far = near.clone();
        far.at = (near.at.0 + far_by.0, near.at.1 + far_by.1);
        let o = near.origin_in(v.origin);
        let mut view = fitted(&scene);
        view.camera = Camera::new((o.0 - 2.0, o.1 - 2.0), Camera::MAX_ZOOM);
        let a = shape(&near, None, &stroke, v.origin, view).bounds;
        view.camera = Camera::new(
            (o.0 + far_by.0 - 2.0, o.1 + far_by.1 - 2.0),
            Camera::MAX_ZOOM,
        );
        let b = shape(&far, None, &stroke, v.origin, view).bounds;
        for (p, q) in [(a.x0, b.x0), (a.y0, b.y0), (a.x1, b.x1), (a.y1, b.y1)] {
            assert!((p - q).abs() <= 0.01, "{a:?} vs {b:?}");
        }
        let (_, painted_at, _) = painted_ops(&far, None, &stroke, v.origin, Camera::MAX_ZOOM);
        assert_eq!(
            painted_at,
            far.origin_in(v.origin),
            "path_of traces from the same origin"
        );
    }

    #[test]
    fn path_of_traces_a_set_from_its_own_origin() {
        let text = "placemat-board version=1\n\narrow \"aHead002\" {\n    from 0 0\n    seed 7\n    \
                    to 100 100\n    head start=none end=arrow\n    stroke \"#1e1e1e\" width=2 roughness=1 dash=solid\n    \
                    z \"a1\"\n}\n";
        let board = placemat_core::board::load(text.as_bytes()).unwrap().board;
        let scene = Scene::build(&board, &MEASURE);
        let v = scene.visible(scene.bounds().unwrap()).next().unwrap();
        let stroke = board.get(v.id).unwrap().stroke;
        let head = v.geometry.rough.last().unwrap();
        assert_ne!(head.at, (0.0, 0.0), "the end head sits at the shaft end");
        // The head traced from the element must land where its ops traced from its own origin do.
        let mut home = head.clone();
        home.at = (0.0, 0.0);
        let view = fitted(&scene);
        // gpui's Path exposes no points, so compare whole built paths: the head from the
        // element against its ops built at its own origin. Both sides share one Debug format,
        // and the inequality proves that format still carries the path's position.
        let built = |set: &OpSet, origin: (f64, f64)| {
            let path = path_of(
                set,
                None,
                &stroke,
                origin,
                view.camera,
                (0.0, 0.0),
                view.scale,
            );
            format!("{:?}", path.unwrap())
        };
        let head_path = built(head, v.origin);
        assert_eq!(
            head_path,
            built(&home, head.origin_in(v.origin)),
            "path_of builds the head at its own origin"
        );
        assert_ne!(
            head_path,
            built(&home, v.origin),
            "a built path shows where it sits"
        );
        // A settled frame places a held outline instead, at the offset of the same origin.
        let settled = |set: &OpSet, origin: (f64, f64)| {
            let anchor = anchor_of(set, None, &stroke, origin, view.camera);
            let outline = outline_of(set, None, &stroke, origin, view.camera, view.scale);
            let path = outline.build(offset_of((0.0, 0.0), anchor));
            format!("{:?}", path.unwrap())
        };
        let held_head = settled(head, v.origin);
        assert_eq!(
            held_head,
            settled(&home, head.origin_in(v.origin)),
            "a held outline sits at the head's own origin"
        );
        assert_ne!(
            held_head,
            settled(&home, v.origin),
            "the offset moves the head"
        );
    }

    #[test]
    fn thin_ink_paints_its_spine_from_the_spine_origin() {
        let board = freedraw_board();
        let scene = Scene::build(&board, &MEASURE);
        let v = scene.visible(scene.bounds().unwrap()).next().unwrap();
        let e = board.get(v.id).unwrap();
        let mut set = v.geometry.rough.first().unwrap().clone();
        set.at = (5.0, 7.0);
        let spine = v.geometry.spine.as_ref().unwrap();
        assert!(ink_thin(e.stroke.width, 0.1), "zoom 0.1 is thin");
        let (_, thin_at, _) = painted_ops(&set, Some(spine), &e.stroke, v.origin, 0.1);
        assert_eq!(
            thin_at,
            spine.origin_in(v.origin),
            "thin ink paints the spine"
        );
        let (_, wide_at, _) = painted_ops(&set, Some(spine), &e.stroke, v.origin, 1.0);
        assert_eq!(
            wide_at,
            set.origin_in(v.origin),
            "wide ink paints its own set"
        );
    }

    /// Each length is far past what people draw and, at zoom 30, inside the range where f32 steps
    /// are a quarter pixel. Rounding grows with the length, so a longer line may miss by more.
    #[test]
    fn a_vertex_100_000_units_out_paints_within_half_a_pixel_at_full_zoom() {
        // A board holds tenths, which zoom 30 makes whole pixels, so the rounding at this length
        // is that of the line's place. Insets from the canvas edge near an eighth of a pixel
        // off a quarter step are the worst for it.
        for (far, inset) in [
            (99_999.9, 10.0),
            (100_000.0, 10.004),
            (100_000.3, 9.9957),
            (100_000.7, 10.021),
        ] {
            // The corner at (far, far) is the lowest and rightmost point, so the stroke's own
            // bottom right corner lies half its width beyond it on both axes.
            let text = format!(
                "placemat-board version=1\n\nline \"farLine1\" {{\n    at 0 0\n    seed 7\n    \
                 points 0 0 0 {far} {far} {far} {far} {}\n    \
                 stroke \"#1e1e1e\" width=2 roughness=0 dash=solid\n    z \"a1\"\n}}\n",
                far - 5.0
            );
            let board = placemat_core::board::load(text.as_bytes()).unwrap().board;
            let scene = Scene::build(&board, &MEASURE);
            let mut view = fitted(&scene);
            view.camera = Camera::new((far - inset, far - inset), Camera::MAX_ZOOM);
            let (mut prices, mut cuts) = (PriceCache::default(), CutStore::default());
            let hidden = BTreeSet::new();
            let planned = plan_cut(&scene, &board, view, None, &hidden, &mut prices, &mut cuts);
            let [p] = planned.as_slice() else {
                panic!("one line, not {}", planned.len());
            };
            let e = board.get(p.item.id).unwrap();
            let (Paint::Stroke { width, .. }, _) =
                set_paint(SetKind::Undashed, &e.stroke, view.camera.zoom)
            else {
                panic!("a line strokes");
            };
            let corner = (12.0, 34.0);
            let vertex = view.camera.to_screen((far, far));
            let beyond = f64::from(width) / 2.0;
            let want = (
                f64::from(corner.0) + vertex.0 + beyond,
                f64::from(corner.1) + vertex.1 + beyond,
            );
            // The first frame strokes the line where it sits; the settled one strokes it at its
            // own origin and moves the outline, which can round differently.
            let mut outlines = OutlineCache::default();
            let key = Key::new(scene.generation(), view.camera.zoom, view.scale);
            for (frame, held) in [("first", false), ("settled", true)] {
                outlines.begin(key);
                let mut sets = 0;
                for (i, set) in p.sets().enumerate() {
                    let culls = prices.culls();
                    let path =
                        set_path(&mut outlines, &mut cuts, p, culls, i, set, e, view, corner);
                    let got = curves_of(&path.unwrap())
                        .iter()
                        .flat_map(|c| [c.p0, c.p1])
                        .fold((f64::MIN, f64::MIN), |m, q| (m.0.max(q.0), m.1.max(q.1)));
                    let off = (got.0 - want.0).hypot(got.1 - want.1);
                    assert!(
                        off <= 0.5,
                        "{frame} frame, set {i}: the vertex at {far} paints {off} px from its place"
                    );
                    sets += 1;
                }
                assert!(sets > 0, "the line paints its strokes, not a dot");
                assert_eq!(outlines.len() > 0, held, "{frame} frame's route");
            }
        }
    }

    /// One freedraw of 81 points about a unit apart along a gentle curve, thin at zoom 0.1,
    /// in the given dash style.
    fn dense_ink_board(dash: &str) -> Board {
        let points: Vec<String> = (0..=80)
            .map(|i: i32| format!("{i} {:.1}", f64::from(i * i) / 80.0))
            .collect();
        let text = format!(
            "placemat-board version=1\n\nfreedraw \"denseInk\" {{\n    at 0 0\n    seed 1\n    \
             points {}\n    stroke \"#1e1e1e\" width=2 roughness=1 dash={dash}\n    z \"a1\"\n}}\n",
            points.join(" ")
        );
        placemat_core::board::load(text.as_bytes()).unwrap().board
    }

    #[test]
    fn a_thinned_spine_prices_the_lines_it_paints() {
        let board = dense_ink_board("solid");
        let scene = Scene::build(&board, &MEASURE);
        let v = scene.visible(scene.bounds().unwrap()).next().unwrap();
        let e = board.get(v.id).unwrap();
        let set = v.geometry.rough.first().unwrap();
        let spine = v.geometry.spine.as_ref().unwrap();
        let mut view = fitted(&scene);
        view.camera = Camera::new((0.0, 0.0), 0.1);
        assert!(ink_thin(e.stroke.width, 0.1), "zoom 0.1 is thin");
        let step = paint::thin_step(0.1, view.scale);
        let lines = |ops: &mut dyn Iterator<Item = Op>| {
            ops.filter(|op| matches!(op, Op::Line(..))).count() as u64
        };
        let all = lines(&mut spine.ops());
        let kept = lines(&mut paint::thinned(spine.ops(), step));
        assert!(
            kept * 4 < all,
            "the spine thins: {kept} of {all} lines kept"
        );
        let priced = shape(set, Some(spine), &e.stroke, v.origin, view).curves;
        assert_eq!(
            priced,
            stroke_curves(kept, 1, 0.0, HAIRLINE_PX),
            "pricing walks the thinned spine"
        );
        let (camera, scale) = (view.camera, view.scale);
        let painted = path_of(
            set,
            Some(spine),
            &e.stroke,
            v.origin,
            camera,
            (0.0, 0.0),
            scale,
        )
        .unwrap();
        let segs = trace(paint::thinned(spine.ops(), step), false, camera.zoom, scale);
        let offset = offset_of((0.0, 0.0), camera.to_screen(spine.origin_in(v.origin)));
        let thinned = Outline::stroke(&segs, HAIRLINE_PX, None)
            .build(offset)
            .unwrap();
        assert_eq!(
            format!("{painted:?}"),
            format!("{thinned:?}"),
            "painting traces the same thinned spine"
        );
        let real = curve_count(&painted);
        assert!(
            real <= priced,
            "{real} painted curves over the {priced} priced"
        );
    }

    #[test]
    fn a_thinned_spine_prices_and_paints_alike_under_any_pan() {
        let board = dense_ink_board("solid");
        let scene = Scene::build(&board, &MEASURE);
        let v = scene.visible(scene.bounds().unwrap()).next().unwrap();
        let e = board.get(v.id).unwrap();
        let set = v.geometry.rough.first().unwrap();
        let spine = v.geometry.spine.as_ref().unwrap();
        let view = fitted(&scene);
        let panned = |origin: (f64, f64)| View {
            camera: Camera::new(origin, 0.1),
            ..view
        };
        let measured = |view: View| {
            let priced = shape(set, Some(spine), &e.stroke, v.origin, view).curves;
            let (camera, scale) = (view.camera, view.scale);
            let path = path_of(
                set,
                Some(spine),
                &e.stroke,
                v.origin,
                camera,
                (0.0, 0.0),
                scale,
            )
            .unwrap();
            (priced, curve_count(&path))
        };
        let near = measured(panned((-3.0, -7.0)));
        assert_eq!(
            near,
            measured(panned((12_345.67, -9_876.54))),
            "a pan changes neither the priced nor the painted curves"
        );
        let whole = paint::walk(spine.ops(), v.origin, view.camera, view.scale).segments;
        assert!(
            near.0 < stroke_curves(whole, 1, 0.0, HAIRLINE_PX),
            "the pan test runs on a thinned spine"
        );
    }

    #[test]
    fn dashed_thin_ink_prices_its_thinned_spine_undashed() {
        let board = dense_ink_board("dashed");
        let scene = Scene::build(&board, &MEASURE);
        let v = scene.visible(scene.bounds().unwrap()).next().unwrap();
        let e = board.get(v.id).unwrap();
        let set = v.geometry.rough.first().unwrap();
        let spine = v.geometry.spine.as_ref().unwrap();
        let mut view = fitted(&scene);
        view.camera = Camera::new((0.0, 0.0), 0.1);
        assert!(ink_thin(e.stroke.width, 0.1), "zoom 0.1 is thin");
        assert_eq!(
            drawn_dash(set, Some(spine), &e.stroke, v.origin, view),
            None,
            "thin ink paints its spine undashed whatever the dash style"
        );
        let step = paint::thin_step(0.1, view.scale);
        let kept = paint::thinned(spine.ops(), step)
            .filter(|op| matches!(op, Op::Line(..)))
            .count() as u64;
        assert_eq!(
            shape(set, Some(spine), &e.stroke, v.origin, view).curves,
            stroke_curves(kept, 1, 0.0, HAIRLINE_PX),
            "priced as the thinned spine with no dash pieces"
        );
        let (camera, scale) = (view.camera, view.scale);
        let painted = path_of(
            set,
            Some(spine),
            &e.stroke,
            v.origin,
            camera,
            (0.0, 0.0),
            scale,
        )
        .unwrap();
        let segs = trace(paint::thinned(spine.ops(), step), false, camera.zoom, scale);
        let offset = offset_of((0.0, 0.0), camera.to_screen(spine.origin_in(v.origin)));
        let thinned = Outline::stroke(&segs, HAIRLINE_PX, None)
            .build(offset)
            .unwrap();
        assert_eq!(
            format!("{painted:?}"),
            format!("{thinned:?}"),
            "painted as the thinned spine with no dash array"
        );
    }

    mod cached {
        use proptest::prelude::{Just, ProptestConfig, prop_assert, prop_oneof};
        use proptest::test_runner::TestRunner;

        use super::*;
        use crate::viewer::prices::{Key, List, PriceCache};

        /// Prices every list of `scene` at `before` into a fresh cache, then asserts each cached
        /// list at `before` and at `after` prices every set and covers each fresh price there.
        fn check(
            board: &Board,
            scene: &Scene,
            before: View,
            after: View,
        ) -> Result<(), proptest::test_runner::TestCaseError> {
            let mut prices = PriceCache::default();
            prices.begin(Key::new(
                scene.generation(),
                before.camera.zoom,
                before.scale,
            ));
            for v in scene.visible(scene.bounds().unwrap()) {
                let e = board.get(v.id).unwrap();
                let spine = v.geometry.spine.as_ref();
                for list in [List::Fill, List::Rough, List::Outline] {
                    let sets = list_sets(v.geometry, list);
                    for view in [before, after] {
                        let mut culls = Culls::default();
                        let cached = cached_list(
                            &mut prices,
                            (list, sets),
                            &v,
                            || board.get(v.id),
                            view,
                            within(item_reach(&v, view), clip_of(view)),
                            &mut culls,
                        );
                        prop_assert!(
                            cached.len() == sets.len(),
                            "{} {list:?} at {:?}: {} prices for {} sets",
                            v.id,
                            view.camera,
                            cached.len(),
                            sets.len()
                        );
                        for (i, (set, cached)) in sets.iter().zip(&cached).enumerate() {
                            let fresh = price(
                                set,
                                spine,
                                &e.stroke,
                                v.origin,
                                view,
                                culls.kept(cached.culled),
                            );
                            prop_assert!(
                                cached.bytes >= fresh.bytes,
                                "{} {list:?}[{i}] at {:?}: cached {} < fresh {}",
                                v.id,
                                view.camera,
                                cached.bytes,
                                fresh.bytes
                            );
                            prop_assert!(
                                cached.shade >= fresh.shade,
                                "{} {list:?}[{i}] at {:?}: cached shade {} < fresh {}",
                                v.id,
                                view.camera,
                                cached.shade,
                                fresh.shade
                            );
                        }
                    }
                }
            }
            Ok(())
        }

        #[test]
        fn a_cached_price_never_undercuts_a_fresh_one_under_any_pan() {
            // Thin ink at zoom 0.1, solid and dashed; dashed boxes and heads; far coordinates.
            // Built once: the cases vary only the camera.
            let boards = [
                all_kinds_board(),
                dense_ink_board("solid"),
                dense_ink_board("dashed"),
                heads_board(),
                extremes_board(),
            ];
            let scenes: Vec<Scene> = boards.iter().map(|b| Scene::build(b, &MEASURE)).collect();
            let cases = (
                0..boards.len(),
                prop_oneof![Just(0.1_f64), 0.1_f64..=30.0],
                prop_oneof![Just(1.0_f64), Just(2.0_f64)],
                // Small pans keep the board on screen; large ones take it far off.
                prop_oneof![
                    (-2.0e3_f64..2.0e3, -2.0e3_f64..2.0e3),
                    (-5.0e4_f64..5.0e4, -5.0e4_f64..5.0e4),
                ],
            );
            let mut runner = TestRunner::new(ProptestConfig::with_cases(64));
            runner
                .run(&cases, |(which, zoom, scale, pan)| {
                    let scene = &scenes[which];
                    let mut before = fitted(scene);
                    before.scale = scale;
                    before.camera = Camera::new(before.camera.origin, zoom);
                    let mut after = before;
                    let o = before.camera.origin;
                    after.camera = Camera::new((o.0 + pan.0 / zoom, o.1 + pan.1 / zoom), zoom);
                    check(&boards[which], scene, before, after)
                })
                .unwrap();
        }

        #[test]
        fn a_price_cached_1e11_px_away_still_covers_the_fresh_one() {
            // The entry is filled with its anchor near 1e11 px, where f64 keeps about 1e-5 px,
            // then read back on screen.
            let board = dense_ink_board("dashed");
            let scene = Scene::build(&board, &MEASURE);
            let far = {
                let mut far = fitted(&scene);
                let (o, zoom) = (far.camera.origin, far.camera.zoom);
                far.camera = Camera::new((o.0 + 1.0e11 / zoom, o.1 - 1.0e11 / zoom), zoom);
                far
            };
            check(&board, &scene, far, fitted(&scene)).unwrap();
        }

        /// The prices of each planned item's rough and simple sets, in plan order.
        fn priced(planned: &[Planned<'_>]) -> Vec<(Vec<Priced>, Vec<Priced>)> {
            planned
                .iter()
                .map(|p| (p.rough.to_vec(), p.simple.to_vec()))
                .collect()
        }

        #[test]
        fn a_cached_price_never_looks_the_element_up_on_the_board() {
            // The second plan runs under the same key against a board with no elements, so
            // every price it returns came from the cache.
            let board = all_kinds_board();
            let scene = Scene::build(&board, &MEASURE);
            let view = fitted(&scene);
            let mut prices = PriceCache::default();
            let warm = plan(&scene, &board, view, None, &BTreeSet::new(), &mut prices);
            let gone = sampled(all_kinds_board(), |_| false);
            let hit = plan(&scene, &gone, view, None, &BTreeSet::new(), &mut prices);
            assert!(
                warm.iter().any(|p| !p.rough.is_empty()),
                "the board prices some rough sets"
            );
            assert_eq!(
                priced(&hit),
                priced(&warm),
                "a hit prices from the cache alone"
            );
        }

        #[test]
        fn a_full_miss_looks_the_element_up_once_and_a_hit_never() {
            let board = all_kinds_board();
            let scene = Scene::build(&board, &MEASURE);
            let view = fitted(&scene);
            let v = scene
                .visible(scene.bounds().unwrap())
                .find(|v| !v.geometry.rough.is_empty() && !v.geometry.outline.is_empty())
                .unwrap();
            let mut prices = PriceCache::default();
            prices.begin(Key::new(scene.generation(), view.camera.zoom, view.scale));
            let lookups = std::cell::Cell::new(0);
            let lookup = || {
                lookups.set(lookups.get() + 1);
                board.get(v.id)
            };
            let mut culls = Culls::default();
            let miss = price_sets(
                &v,
                Detail::Full,
                lookup,
                view,
                &mut prices,
                &mut FillStore::default(),
                &mut culls,
                &mut Pools::default(),
            );
            assert_eq!(lookups.get(), 1, "every list of a miss shares one lookup");
            let mut again = Culls::default();
            let hit = price_sets(
                &v,
                Detail::Full,
                lookup,
                view,
                &mut prices,
                &mut FillStore::default(),
                &mut again,
                &mut Pools::default(),
            );
            assert_eq!(lookups.get(), 1, "a hit does not look the element up");
            assert_eq!(hit, miss, "the hit reads back the miss");
            assert_eq!(again, culls, "the hit keeps what the miss kept");
            assert_eq!(
                miss.rough.len(),
                v.geometry.rough.len(),
                "every rough set priced"
            );
            assert_eq!(
                miss.outline.len(),
                v.geometry.outline.len(),
                "every outline set priced"
            );
        }

        #[test]
        fn an_element_missing_from_the_board_prices_nothing() {
            let board = all_kinds_board();
            let scene = Scene::build(&board, &MEASURE);
            let gone = sampled(all_kinds_board(), |_| false);
            let planned = plan(
                &scene,
                &gone,
                fitted(&scene),
                None,
                &BTreeSet::new(),
                &mut PriceCache::default(),
            );
            assert!(!planned.is_empty(), "the scene still culls its items");
            assert!(
                planned
                    .iter()
                    .all(|p| p.rough.is_empty() && p.simple.is_empty()),
                "a miss with no element pushes no prices"
            );
        }
    }

    /// How many items the limits board paints as dots at fit at scale 2, pinned to the
    /// calibrated pool.
    #[test]
    fn the_limits_board_at_fit_paints_the_calibrated_number_of_dots() {
        let board = limits_board();
        let scene = Scene::build(&board, &MEASURE);
        let planned = plan(
            &scene,
            &board,
            fitted(&scene),
            None,
            &BTreeSet::new(),
            &mut PriceCache::default(),
        );
        let dots = planned
            .iter()
            .filter(|p| p.grant.detail == Detail::Dot)
            .count();
        assert_eq!(dots, 9820, "items painted as dots");
    }

    /// One monotone curve of a built path: top and bottom ends, quadratic terms, winding sign.
    #[derive(Clone, Copy, Debug, PartialEq)]
    struct Curve {
        p0: (f64, f64),
        p1: (f64, f64),
        a: (f64, f64),
        b: (f64, f64),
        sign: f64,
    }

    /// The curves of `path`, read from its Debug text (`PathCurve { p0, p1, a, b, sign, pad }`).
    fn curves_of(path: &Path) -> Vec<Curve> {
        let text = format!("{path:?}");
        text.split("PathCurve")
            .skip(1)
            .map(|chunk| {
                let n: Vec<f64> = chunk
                    .split(": ")
                    .skip(1)
                    .filter_map(|piece| {
                        let end = piece
                            .find(|c: char| {
                                !(c.is_ascii_digit() || matches!(c, '.' | '-' | 'e' | 'E' | '+'))
                            })
                            .unwrap_or(piece.len());
                        piece[..end].parse().ok()
                    })
                    .collect();
                Curve {
                    p0: (n[0], n[1]),
                    p1: (n[2], n[3]),
                    a: (n[4], n[5]),
                    b: (n[6], n[7]),
                    sign: n[8],
                }
            })
            .collect()
    }

    /// The winding at `(x, y)`: each curve crossing the row y left of x adds its sign.
    fn winding(curves: &[Curve], (x, y): (f64, f64)) -> i32 {
        let mut w = 0.0;
        for c in curves.iter().filter(|c| c.p0.1 <= y && y < c.p1.1) {
            // y(t) = a.y t^2 + b.y t + p0.y is monotone on [0, 1].
            let (qa, qb, qc) = (c.a.1, c.b.1, c.p0.1 - y);
            let t = if qa.abs() < 1e-12 {
                -qc / qb
            } else {
                let d = (qb * qb - 4.0 * qa * qc).max(0.0).sqrt();
                let r = (-qb - d) / (2.0 * qa);
                if (0.0..=1.0).contains(&r) {
                    r
                } else {
                    (-qb + d) / (2.0 * qa)
                }
            };
            if c.a.0 * t * t + c.b.0 * t + c.p0.0 < x {
                w += c.sign;
            }
        }
        w as i32
    }

    /// A box outline drawn at roughness 0, so each edge's box is its stroke's own extent.
    fn edge_board(width: u32, height: u32) -> Board {
        let text = format!(
            "placemat-board version=1\n\nrect \"edgeBox0\" {{\n    at 0 0\n    seed 1\n    size {width} {height}\n    \
             fill none\n    stroke \"#1e1e1e\" width=2 roughness=0 dash=solid\n    z \"a1\"\n}}\n"
        );
        placemat_core::board::load(text.as_bytes()).unwrap().board
    }

    /// The device boxes of the box outline's subpaths at `view`.
    fn edge_parts(board: &Board, scene: &Scene, view: View) -> Vec<Shape> {
        let v = scene.visible(scene.bounds().unwrap()).next().unwrap();
        let set = v
            .geometry
            .rough
            .iter()
            .find(|s| s.kind == SetKind::Stroke)
            .unwrap();
        let mut parts = Vec::new();
        shape_parts(
            set,
            v.geometry.spine.as_ref(),
            &board.get(v.id).unwrap().stroke,
            v.origin,
            view,
            &mut parts,
            &mut Vec::new(),
        );
        parts
    }

    /// Zoom 1 at scale 2 with camera y at `y`, shifted so the leftmost edge's box ends `gap`
    /// device px left of the clip (or, `right`, the rightmost edge's box starts `gap` px past it).
    fn band_view(board: &Board, scene: &Scene, right: bool, gap: f64, y: f64) -> View {
        let mut view = fitted(scene);
        view.camera = Camera::new((-100.0, y), 1.0);
        let parts = edge_parts(board, scene, view);
        let clip = clip_of(view);
        let shift = if right {
            parts
                .iter()
                .map(|p| p.bounds.x0)
                .fold(f64::NEG_INFINITY, f64::max)
                - (clip.x1 + gap)
        } else {
            parts
                .iter()
                .map(|p| p.bounds.x1)
                .fold(f64::INFINITY, f64::min)
                - (clip.x0 - gap)
        };
        // The camera moving right by `shift` device px moves the content left by as much.
        view.camera = Camera::new((-100.0 + shift / view.scale, y), 1.0);
        view
    }

    fn near_band(scene: &Scene) -> View {
        band_view(&edge_board(200, 2000), scene, false, 0.25, 500.0)
    }

    #[test]
    fn a_culled_set_keeps_coverage_and_winding_inside_the_clip() {
        // Near: the left edge 0.25 px left of the clip, top and bottom far off. Far: a box 4e6 px
        // wide whose right edge sits 0.25 px right of the clip, its anchor ~4e6 px away (< 2^23).
        for (name, width, height, right, y) in [
            ("near", 200, 2000, false, 500.0),
            ("far", 2_000_000, 400, true, -100.0),
        ] {
            let board = edge_board(width, height);
            let scene = Scene::build(&board, &MEASURE);
            let view = band_view(&board, &scene, right, 0.25, y);
            let clip = clip_of(view);
            let parts = edge_parts(&board, &scene, view);
            let edge = if right {
                parts
                    .iter()
                    .map(|p| p.bounds.x0)
                    .fold(f64::NEG_INFINITY, f64::max)
                    - clip.x1
            } else {
                clip.x0
                    - parts
                        .iter()
                        .map(|p| p.bounds.x1)
                        .fold(f64::INFINITY, f64::min)
            };
            assert!(
                (edge - 0.25).abs() < 0.01,
                "{name}: the band edge sits {edge} px out"
            );
            let mut prices = PriceCache::default();
            let planned = plan(&scene, &board, view, None, &BTreeSet::new(), &mut prices);
            let culls = prices.culls();
            let p = planned
                .iter()
                .find(|p| p.grant.detail == Detail::Full)
                .unwrap();
            let e = board.get(p.item.id).unwrap();
            let spine = p.v.geometry.spine.as_ref();
            let index =
                p.v.geometry
                    .rough
                    .iter()
                    .position(|s| s.kind == SetKind::Stroke)
                    .unwrap();
            let set = &p.v.geometry.rough[index];
            let kept = p.kept(culls, index).unwrap();
            assert!(kept.len() < parts.len(), "{name}: some edge is dropped");
            let painted = painted_ops(set, spine, &e.stroke, p.v.origin, view.camera.zoom);
            let anchor = view.camera.to_screen(painted.1).0 * view.scale;
            if right {
                assert!(
                    anchor.abs() > 1.0e6 && anchor.abs() < 8_388_608.0,
                    "{name}: anchor {anchor}"
                );
            }
            let offset = offset_of((0.0, 0.0), view.camera.to_screen(painted.1));
            let mut outlines = Parts::default();
            let dash = walked_dash(set, &e.stroke, painted, view.camera, view.scale);
            traced(set, &e.stroke, painted, view.camera, view.scale, dash)
                .trace_parts(None, &mut outlines);
            assert_eq!(outlines.outlines.len(), parts.len());
            // Every dropped subpath's outline, grown by 1 px of anti-aliasing, misses the clip.
            for (i, o) in outlines.outlines.iter().enumerate() {
                if kept.contains(&(i as u32)) {
                    continue;
                }
                let Some(path) = o.as_ref().unwrap().build(offset) else {
                    continue;
                };
                let s = view.scale;
                let points: Vec<(f64, f64)> = curves_of(&path)
                    .iter()
                    .flat_map(|c| [c.p0, c.p1, (c.p0.0 + c.b.0 / 2.0, c.p0.1 + c.b.1 / 2.0)])
                    .map(|(x, y)| (x * s, y * s))
                    .collect();
                let lo = points.iter().fold((f64::INFINITY, f64::INFINITY), |m, p| {
                    (m.0.min(p.0), m.1.min(p.1))
                });
                let hi = points
                    .iter()
                    .fold((f64::NEG_INFINITY, f64::NEG_INFINITY), |m, p| {
                        (m.0.max(p.0), m.1.max(p.1))
                    });
                let misses = hi.0 + 1.0 <= clip.x0
                    || lo.0 - 1.0 >= clip.x1
                    || hi.1 + 1.0 <= clip.y0
                    || lo.1 - 1.0 >= clip.y1;
                assert!(
                    misses,
                    "{name}: dropped subpath {i} spans {lo:?}..{hi:?}, reaching the clip {clip:?}"
                );
            }
            // Winding inside the clip is the same culled and unculled, under either rule.
            let full = path_of(
                set,
                spine,
                &e.stroke,
                p.v.origin,
                view.camera,
                (0.0, 0.0),
                view.scale,
            )
            .unwrap();
            let culled = path_kept(
                set,
                spine,
                &e.stroke,
                p.v.origin,
                view.camera,
                (0.0, 0.0),
                view.scale,
                Some(kept),
                None,
                dash_at(set, spine, &e.stroke, p.v.origin, view.camera, view.scale),
            )
            .unwrap();
            let (cf, cc) = (curves_of(&full), curves_of(&culled));
            assert!(cc.len() < cf.len(), "{name}: the cull dropped curves");
            let (w, h) = view.viewport;
            let band_x = if right { w - 4.0 } else { 0.0 };
            let comb = (0..64).flat_map(move |i| {
                (0..16).map(move |j| {
                    (
                        band_x + f64::from(j) * 0.25 + 0.0625,
                        f64::from(i) * h / 64.0 + 0.37,
                    )
                })
            });
            let grid = (0..64).flat_map(move |i| {
                (0..40).map(move |j| {
                    (
                        f64::from(i) * w / 64.0 + 0.37,
                        f64::from(j) * h / 40.0 + 0.41,
                    )
                })
            });
            let mut inked = 0;
            // A sample at each kept part's box centre lands on a kept edge whatever the grid misses.
            let centres: Vec<(f64, f64)> = kept
                .iter()
                .map(|&i| {
                    let b = parts[i as usize].bounds;
                    (
                        ((b.x0 + b.x1) / 2.0 / view.scale).clamp(0.0, w),
                        ((b.y0 + b.y1) / 2.0 / view.scale).clamp(0.0, h),
                    )
                })
                .collect();
            for at in comb.chain(grid).chain(centres) {
                let (a, b) = (winding(&cf, at), winding(&cc, at));
                assert_eq!(a != 0, b != 0, "{name} nonzero at {at:?}");
                assert_eq!(a % 2 != 0, b % 2 != 0, "{name} even-odd at {at:?}");
                inked += usize::from(a != 0);
            }
            assert!(inked > 0, "{name}: some sample lands on a kept edge");
        }
    }

    /// A long thin hachured box: at zoom 30 a few hachure lines cross the canvas and thousands lie
    /// far off, so the culled set bins in far finer cells than its whole box.
    fn long_hachure_board() -> Board {
        let text = "placemat-board version=1\n\nrect \"longBox0\" {\n    at 0 0\n    seed 1\n    size 20000 100\n    \
                    fill \"#a5d8ff\" style=hachure\n    stroke \"#1e1e1e\" width=2 roughness=1 dash=solid\n    z \"a1\"\n}\n";
        placemat_core::board::load(text.as_bytes()).unwrap().board
    }

    fn on_long_hachure(scene: &Scene) -> View {
        let mut view = fitted(scene);
        let half = (VIEWPORT.0 / 2.0, VIEWPORT.1 / 2.0);
        view.camera = Camera::new(
            (
                10_000.0 - half.0 / Camera::MAX_ZOOM,
                50.0 - half.1 / Camera::MAX_ZOOM,
            ),
            Camera::MAX_ZOOM,
        );
        view
    }

    /// A staircase line 4000 units square in 20-unit steps: each step is its own short subpath,
    /// so at zoom 30 the kept union is about the canvas on both axes while the whole box is
    /// thousands of canvases wide and tall, and GPUI bins the kept steps in far finer cells.
    fn staircase_board() -> Board {
        let points: Vec<String> = (0..200)
            .flat_map(|i| [(20 * i, 20 * i), (20 * (i + 1), 20 * i)])
            .map(|(x, y)| format!("{x} {y}"))
            .collect();
        let text = format!(
            "placemat-board version=1\n\nline \"stairLine0\" {{\n    at 0 0\n    seed 1\n    points {}\n    \
             stroke \"#1e1e1e\" width=2 roughness=1 dash=solid\n    z \"a1\"\n}}\n",
            points.join(" ")
        );
        placemat_core::board::load(text.as_bytes()).unwrap().board
    }

    fn on_staircase(scene: &Scene) -> View {
        let mut view = fitted(scene);
        let half = (VIEWPORT.0 / 2.0, VIEWPORT.1 / 2.0);
        view.camera = Camera::new(
            (
                2_000.0 - half.0 / Camera::MAX_ZOOM,
                2_000.0 - half.1 / Camera::MAX_ZOOM,
            ),
            Camera::MAX_ZOOM,
        );
        view
    }

    #[test]
    fn culled_sets_bin_and_shade_within_their_price_over_a_pan_sweep() {
        let sweep: &[(f64, f64)] = &[
            (0.125, 0.25),
            (0.3, 0.45),
            (37.5, -3.0),
            (-401.25, 12.5),
            (1000.0, 0.0),
        ];
        // The band's box is 200 px wide, so its far pan stays short of carrying it off-canvas;
        // the half-pixel pan keeps its left edge inside the cull band, just off the canvas.
        let band: &[(f64, f64)] = &[
            (0.125, 0.25),
            (0.3, 0.45),
            (37.5, -3.0),
            (-0.5, 12.5),
            (-101.25, 12.5),
            (1000.0, 0.0),
        ];
        type At = fn(&Scene) -> View;
        type Case<'a> = (&'a str, Board, At, &'a [(f64, f64)]);
        let cases: [Case<'_>; 4] = [
            ("long hachure", long_hachure_board(), on_long_hachure, sweep),
            ("staircase", staircase_board(), on_staircase, sweep),
            ("near band", edge_board(200, 2000), near_band, band),
            ("extremes", extremes_board(), at_max_zoom, sweep),
        ];
        for (name, board, at, pans) in &cases {
            let scene = Scene::build(board, &MEASURE);
            let mut prices = PriceCache::default();
            let planned = plan(
                &scene,
                board,
                at(&scene),
                None,
                &BTreeSet::new(),
                &mut prices,
            );
            let culls = prices.culls();
            let painted = planned
                .iter()
                .flat_map(|p| p.rough.iter().chain(&p.simple))
                .map(|c| culls.kept(c.culled))
                .any(|k| k.is_some_and(|k| !k.is_empty()));
            assert!(painted, "{name}: the frame paints a culled set");
            assert_shaded_within(name, board, ("culled", *at), pans);
        }
        // A frame that bins no set would pass the sweep vacuously, so every band frame must bin one.
        let board = edge_board(200, 2000);
        let scene = Scene::build(&board, &MEASURE);
        let view = near_band(&scene);
        for &(dx, dy) in std::iter::once(&(0.0, 0.0)).chain(band) {
            let mut v = view;
            v.camera.pan(dx, dy);
            let b = bin_frame("near band", &scene, &board, v);
            assert!(b.sets > 0, "near band at pan ({dx}, {dy}) binned no set");
        }
    }

    #[test]
    fn a_culled_fill_bins_within_the_price_of_its_kept_contour() {
        // A large square on the canvas and a tiny one far off, as one two-contour fill. Culling
        // keeps the large one, whose interior tiles bin in cells sized to it, not the whole box.
        let board = edge_board(200, 2000);
        let view = fitted(&Scene::build(&board, &MEASURE));
        let square = |x0: f32, y0: f32, x1: f32, y1: f32| {
            [
                Seg::Move(x0, y0),
                Seg::Line(x1, y0),
                Seg::Line(x1, y1),
                Seg::Line(x0, y1),
                Seg::Close,
            ]
        };
        let (on, far) = (
            (200.0, 200.0, 1000.0, 700.0),
            (5.0e5, 5.0e5, 5.0e5 + 2.0, 5.0e5 + 2.0),
        );
        let s = view.scale;
        let record = |(x0, y0, x1, y1): (f64, f64, f64, f64)| {
            let device = Rect::new(x0 * s, y0 * s, x1 * s, y1 * s);
            Record::new(
                4,
                device,
                2.0 * (device.width() + device.height()),
                (0.0, 0.0),
                0,
            )
        };
        let whole = Rect::new(on.0 * s, on.1 * s, far.2 * s, far.3 * s);
        let l1 = 2.0 * s * ((800.0 + 500.0) + (2.0 + 2.0));
        let entry = Entry::new(8, whole, l1, (0.0, 0.0));
        let mut cache = PriceCache::default();
        cache.begin(Key::new(1, 1.0, s));
        let mut got = Vec::new();
        cache.costs(
            0,
            List::Outline,
            (0.0, 0.0),
            clip_of(view),
            false,
            |sets| sets.push(entry, [record(on), record(far)]),
            |_, _| {},
            |c, k, _| got.push((c, k.map(|(k, _)| k.to_vec()))),
        );
        let [(cost, kept)] = got.as_slice() else {
            panic!("one set, one price: {got:?}");
        };
        assert_eq!(
            kept.as_deref(),
            Some(&[0_u32][..]),
            "only the on-canvas square is kept"
        );
        let (x0, y0, x1, y1) = on;
        let path = Outline::fill(
            square(x0 as f32, y0 as f32, x1 as f32, y1 as f32).to_vec(),
            false,
        )
        .build((0.0, 0.0))
        .unwrap();
        let (real, e1) = bin(path, view);
        assert!(
            real <= cost.bytes,
            "{real} bytes binned over the culled price {}",
            cost.bytes
        );
        assert!(
            e1 <= cost.shade as f64,
            "{e1} shade over the culled price {}",
            cost.shade
        );
    }

    #[test]
    fn the_direct_route_from_the_starts_paints_what_the_filtered_route_paints() {
        // A board, its name and the view it is culled under; then a hand-built set and its list.
        type Case = (&'static str, Board, fn(&Scene) -> View);
        type Hand<'a> = (SetKind, &'a Vec<Op>, &'a [u32], &'a [u32]);
        let cases: [Case; 3] = [
            ("extremes", extremes_board(), at_max_zoom),
            ("near band", edge_board(200, 2000), near_band),
            ("long hachure", long_hachure_board(), on_long_hachure),
        ];
        for (name, board, at) in &cases {
            let scene = Scene::build(board, &MEASURE);
            let view = at(&scene);
            let mut prices = PriceCache::default();
            let planned = plan(&scene, board, view, None, &BTreeSet::new(), &mut prices);
            let culls = prices.culls();
            let mut culled = 0;
            for p in &planned {
                let e = board.get(p.item.id).unwrap();
                let spine = p.v.geometry.spine.as_ref();
                for (i, set) in p.sets().enumerate() {
                    let (Some(kept), Some(starts)) = (p.kept(culls, i), p.starts(culls, i)) else {
                        assert!(
                            p.kept(culls, i).is_none() && p.starts(culls, i).is_none(),
                            "{name}: starts follow the kept list"
                        );
                        continue;
                    };
                    assert_eq!(
                        kept.len(),
                        starts.len(),
                        "{name}: one start per kept subpath"
                    );
                    culled += 1;
                    let route = |s: Option<&[u32]>| {
                        let built = path_kept(
                            set,
                            spine,
                            &e.stroke,
                            p.v.origin,
                            view.camera,
                            (8.0, 40.0),
                            view.scale,
                            Some(kept),
                            s,
                            dash_at(set, spine, &e.stroke, p.v.origin, view.camera, view.scale),
                        );
                        format!("{built:?}")
                    };
                    assert_eq!(
                        route(Some(starts)),
                        route(None),
                        "{name}: {} {:?}",
                        p.item.id,
                        set.kind
                    );
                }
            }
            assert!(culled > 0, "{name}: some painted set is culled");
        }
        // Hand-built sets: a dashed one with a zero-length subpath, and one drawn before its first Move.
        let stroke = caps_board(30, "dashed").elements().next().unwrap().stroke;
        let camera = Camera::new((-10.0, -10.0), 1.0);
        let rows = vec![
            Op::Move(0.0, 0.0),
            Op::Line(200.0, 0.0),
            Op::Move(50.0, 50.0),
            Op::Line(50.0, 50.0),
            Op::Move(0.0, 100.0),
            Op::Line(200.0, 100.0),
        ];
        let led = vec![
            Op::Line(10.0, 0.0),
            Op::Line(20.0, 5.0),
            Op::Move(0.0, 50.0),
            Op::Line(30.0, 60.0),
        ];
        let hand: [Hand<'_>; 5] = [
            (SetKind::Stroke, &rows, &[0, 1], &[0, 2]),
            (SetKind::Stroke, &rows, &[1], &[2]),
            (SetKind::Stroke, &rows, &[0, 2], &[0, 4]),
            (SetKind::Undashed, &led, &[0], &[0]),
            (SetKind::Undashed, &led, &[1], &[2]),
        ];
        for (kind, ops, kept, starts) in hand {
            let set = OpSet::new(kind, ops.clone());
            let o = (0.0, 0.0);
            let route = |s: Option<&[u32]>| {
                format!(
                    "{:?}",
                    path_kept(
                        &set,
                        None,
                        &stroke,
                        o,
                        camera,
                        o_f32(),
                        SCALE,
                        Some(kept),
                        s,
                        dash_at(&set, None, &stroke, o, camera, SCALE)
                    )
                )
            };
            assert_eq!(route(Some(starts)), route(None), "{kind:?} kept {kept:?}");
        }
    }

    #[test]
    fn past_the_record_cap_no_set_is_culled_and_each_prices_and_paints_whole() {
        let board = extremes_board();
        let scene = Scene::build(&board, &MEASURE);
        let view = at_max_zoom(&scene);
        let culls = |prices: &mut PriceCache| {
            plan(&scene, &board, view, None, &BTreeSet::new(), prices)
                .iter()
                .flat_map(|p| p.rough.iter().chain(&p.simple))
                .filter(|c| c.culled != Culled::WHOLE)
                .count()
        };
        assert!(
            culls(&mut PriceCache::default()) > 0,
            "under the cap extremes culls"
        );
        let mut capped = PriceCache::with_cap(0);
        assert_eq!(culls(&mut capped), 0, "past the cap no set is culled");
        assert_eq!(capped.records(), 0, "past the cap no record is held");
        let clip = clip_of(view);
        // A set whose records the cap dropped walks once, at fill, and never on a later frame.
        let walked = capped.walked();
        assert_eq!(walked, 0, "the first frame walks the crossing sets at fill");
        let again = plan(&scene, &board, view, None, &BTreeSet::new(), &mut capped);
        assert_eq!(
            capped.walked(),
            walked,
            "past the cap a dropped set is re-walked"
        );
        let culls = capped.culls();
        let (mut cut, mut whole) = (0, 0);
        for p in again {
            let e = board.get(p.item.id).unwrap();
            let spine = p.v.geometry.spine.as_ref();
            let (sx, sy) = view.camera.to_screen(p.v.origin);
            let anchor = (sx * view.scale, sy * view.scale);
            // Every priced set, whatever detail the item was granted, prices as today's whole entry
            // or as its own cut.
            let rough = p.v.geometry.rough.iter().zip(&p.rough);
            let outline =
                p.v.geometry
                    .outline
                    .iter()
                    .filter(|s| paint::simple_paints(s.kind));
            for (i, (set, priced)) in rough.chain(outline.zip(&p.simple)).enumerate() {
                let want = if p.is_cut(i) {
                    cut += 1;
                    hatch_cut::fresh_cut(set, e, p.v.origin, view).cost(anchor, clip)
                } else {
                    whole += 1;
                    let sh = shape(set, spine, &e.stroke, p.v.origin, view);
                    Entry::new(sh.curves, sh.bounds, sh.l1, anchor).cost(anchor, clip)
                };
                assert_eq!(
                    (priced.bytes, priced.shade),
                    (want.bytes, want.shade),
                    "{} set {i}: priced on its whole box or its own cut",
                    p.item.id
                );
            }
            for i in 0..p.sets().count() {
                assert!(
                    p.kept(culls, i).is_none() && p.starts(culls, i).is_none(),
                    "{}: set {i} paints its full path",
                    p.item.id
                );
            }
        }
        assert!(cut > 0 && whole > 0, "{cut} sets cut, {whole} whole");
    }

    #[test]
    fn the_fill_list_holds_the_fill_lines_alone_and_rough_the_rest_in_order() {
        let boards = [
            ("all kinds", all_kinds_board()),
            ("extremes", extremes_board()),
            ("heads", heads_board()),
        ];
        let (mut hatched, mut solid) = (0, 0);
        for (name, board) in &boards {
            let scene = Scene::build(board, &MEASURE);
            for v in scene.visible(scene.bounds().unwrap()) {
                let g = v.geometry;
                let (fill, rough) = (list_sets(g, List::Fill), list_sets(g, List::Rough));
                assert!(
                    fill.iter().all(|s| s.kind == SetKind::Sketch),
                    "{name} {}: only fill lines in Fill",
                    v.id
                );
                assert!(
                    rough.iter().all(|s| s.kind != SetKind::Sketch),
                    "{name} {}: no fill lines in Rough",
                    v.id
                );
                assert!(
                    fill.iter().chain(rough).eq(&g.rough),
                    "{name} {}: Fill then Rough is the paint order",
                    v.id
                );
                assert_eq!(list_sets(g, List::Outline), g.outline, "{name} {}", v.id);
                hatched += usize::from(!fill.is_empty());
                solid += usize::from(rough.iter().any(|s| s.kind == SetKind::Fill));
            }
        }
        assert!(hatched > 0 && solid > 0, "{hatched} hatched, {solid} solid");
    }

    #[test]
    fn each_painted_set_takes_its_slot_from_its_own_list() {
        let board = hachured_box(1000);
        let scene = Scene::build(&board, &MEASURE);
        let view = fitted(&scene);
        let mut prices = PriceCache::default();
        let mut planned = plan(&scene, &board, view, None, &BTreeSet::new(), &mut prices);
        let p = &mut planned[0];
        let slots = |p: &Planned<'_>| -> Vec<(SetKind, Slot)> {
            let sets = p.sets().enumerate();
            sets.map(|(i, s)| (s.kind, p.slot(i).unwrap())).collect()
        };
        assert_eq!(p.grant.detail, Detail::Full);
        assert_eq!(
            slots(p),
            [
                (SetKind::Sketch, (0, List::Fill, 0)),
                (SetKind::Stroke, (0, List::Rough, 0)),
            ],
            "the fill never shifts the outline's index"
        );
        p.grant.detail = Detail::Simple;
        assert_eq!(slots(p), [(SetKind::Stroke, (0, List::Outline, 0))]);
    }

    /// The subpaths of each fill `planned` looked at, topmost first.
    fn looked(planned: &[Planned<'_>]) -> Vec<u64> {
        let fills = planned.iter().rev().filter_map(|p| match p.fill {
            FillLook::Looked { subpaths } => Some(subpaths),
            FillLook::Absent | FillLook::Skipped { .. } => None,
        });
        fills.collect()
    }

    /// Plans one frame and returns it with the fill subpaths it walked, record walks included.
    fn plan_counted<'a>(
        scene: &'a Scene,
        board: &Board,
        view: View,
        prices: &mut PriceCache,
    ) -> (Vec<Planned<'a>>, u64) {
        let before = FILL_WALKED.with(std::cell::Cell::get);
        let planned = plan(scene, board, view, None, &BTreeSet::new(), prices);
        (planned, FILL_WALKED.with(std::cell::Cell::get) - before)
    }

    /// The fitted view zoomed in `times` about the canvas centre.
    fn fit_times(scene: &Scene, times: f64) -> View {
        let mut view = fitted(scene);
        view.camera
            .zoom_about((VIEWPORT.0 / 2.0, VIEWPORT.1 / 2.0), times);
        view
    }

    /// The subpaths of one 4,000-unit cross-hatched box's fill.
    const BOX_SUBPATHS: u64 = 5_644;
    /// The fewest such boxes that tell a frame stopped at the limit from one that reads them all.
    const BOXES: usize = 14;

    #[test]
    fn a_fills_subpaths_are_counted_without_a_walk() {
        let boards = [
            ("all kinds", all_kinds_board()),
            ("extremes", extremes_board()),
            ("stack", cross_hatched_boxes(1, 4000)),
        ];
        let mut counted = 0;
        for (name, board) in &boards {
            let scene = Scene::build(board, &MEASURE);
            for v in scene.visible(scene.bounds().unwrap()) {
                let lines = list_sets(v.geometry, List::Fill);
                let moves = lines
                    .iter()
                    .flat_map(OpSet::ops)
                    .filter(|op| matches!(op, Op::Move(..)))
                    .count();
                assert_eq!(subpaths_of(lines) as usize, moves, "{name} {}", v.id);
                counted += moves;
            }
        }
        assert!(counted as u64 > BOX_SUBPATHS, "some fill was counted");
    }

    #[test]
    fn stacked_boxes_at_fit_look_at_fills_up_to_the_limit() {
        let board = cross_hatched_boxes(BOXES, 4000);
        let scene = Scene::build(&board, &MEASURE);
        let view = fitted(&scene);
        let (planned, walked) = plan_counted(&scene, &board, view, &mut PriceCache::default());
        assert_eq!(planned.len(), BOXES);
        // The slot pays the top box, so the outlines under it still fit the pool, and only the
        // limit stops the looking.
        assert_eq!(looked(&planned), [BOX_SUBPATHS; 13]);
        assert_eq!(walked, 13 * BOX_SUBPATHS, "no other fill was walked");
        let top = planned.last().unwrap();
        assert!(whole(&top.cost, &top.grant), "{:?}", top.grant);
        for p in &planned[..BOXES - 1] {
            assert_eq!(p.grant.detail, Detail::Simple, "{:?}", p.cost);
        }
        for p in &planned[..BOXES - 13] {
            assert!(matches!(p.fill, FillLook::Skipped { .. }), "{:?}", p.fill);
            assert!(p.rough.is_empty(), "nothing to paint at Full");
        }
        assert_the_rule("stack at fit", &planned);
    }

    #[test]
    fn stacked_boxes_zoomed_in_stop_at_the_fill_limit() {
        let board = cross_hatched_boxes(BOXES, 4000);
        let scene = Scene::build(&board, &MEASURE);
        let view = fit_times(&scene, 4.0);
        let (planned, walked) = plan_counted(&scene, &board, view, &mut PriceCache::default());
        // Twelve boxes stay under the limit, so the thirteenth is the last looked at.
        assert_eq!(looked(&planned), [BOX_SUBPATHS; 13]);
        assert_eq!(walked, 13 * BOX_SUBPATHS);
        let bottom = &planned[0];
        let FillLook::Skipped { at_least } = bottom.fill else {
            panic!("the bottom fill was looked at");
        };
        assert_eq!(at_least, PathCost::new(0, 0), "its outline is off canvas");
        assert_ne!(
            bottom.grant.detail,
            Detail::Full,
            "a lower bound that fits is never granted Full"
        );
        assert_the_rule("stack at 4x fit", &planned);
    }

    /// One priced set without its place in a table: bytes, shade, dash, kept list and starts.
    type PriceRow = (u64, u64, [f32; 2], Option<Vec<u32>>, Option<Vec<u32>>);

    fn price_rows(priced: &[Priced], culls: &Culls) -> Vec<PriceRow> {
        let list = |l: Option<&[u32]>| l.map(<[u32]>::to_vec);
        priced
            .iter()
            .map(|p| {
                let (kept, starts) = (culls.kept(p.culled), culls.starts(p.culled));
                (p.bytes, p.shade, p.dash, list(kept), list(starts))
            })
            .collect()
    }

    /// `p`'s rough and simple sets, its fill among them whatever the frame looked at, priced
    /// through `prices` into `culls`.
    fn every_set(
        p: &Planned<'_>,
        board: &Board,
        view: View,
        prices: &mut PriceCache,
        culls: &mut Culls,
    ) -> (Vec<Priced>, Vec<Priced>) {
        let inside = within(item_reach(&p.v, view), clip_of(view));
        let lookup = || board.get(p.v.id);
        let mut list = |list| {
            let sets = list_sets(p.v.geometry, list);
            cached_list(prices, (list, sets), &p.v, lookup, view, inside, culls)
        };
        let mut rough = Vec::new();
        if p.item.detail == Detail::Full {
            rough = list(List::Fill);
            rough.extend(list(List::Rough));
        }
        if p.item.detail == Detail::Dot {
            return (rough, Vec::new());
        }
        let kinds = p.v.geometry.outline.iter().map(|s| s.kind);
        let simple = kinds
            .zip(list(List::Outline))
            .filter(|(kind, _)| paint::simple_paints(*kind))
            .map(|(_, priced)| priced);
        (rough, simple.collect())
    }

    /// `p`'s cost with the exact prices `every_set` gave.
    fn full_cost(p: &Planned<'_>, (rough, simple): &(Vec<Priced>, Vec<Priced>)) -> Cost {
        // Kept apart from the planner's `total` on purpose, so a fault there shows.
        let sum = |sets: &[Priced], of: fn(&Priced) -> u64| {
            sets.iter().map(of).fold(0, u64::saturating_add)
        };
        Cost::new(
            p.item.detail,
            sum(rough, |s| s.bytes),
            sum(simple, |s| s.bytes),
            p.cost.glyphs,
            sum(rough, |s| s.shade),
            sum(simple, |s| s.shade),
        )
    }

    /// Asserts `planned` grants and paints what `allocate` does with every fill priced and the
    /// slot then raises, through `full`, a cache that has seen the same frames. `culls` is
    /// `planned`'s table.
    fn assert_as_with_every_fill(
        name: &str,
        planned: &[Planned<'_>],
        culls: &Culls,
        board: &Board,
        view: View,
        full: &mut PriceCache,
    ) {
        let mut table = Culls::default();
        let priced: Vec<_> = planned
            .iter()
            .map(|p| every_set(p, board, view, full, &mut table))
            .collect();
        let costs: Vec<Cost> = planned
            .iter()
            .zip(&priced)
            .map(|(p, sets)| full_cost(p, sets))
            .collect();
        let mut pools = Pools::default();
        let mut grants: Vec<Grant> = costs.iter().rev().map(|c| pools.grant(c)).collect();
        grants.reverse();
        assert_eq!(grants, allocate(&costs), "{name}");
        // Nothing is cut at these views, so the slot can only raise an item whole.
        for ((p, cost), grant) in planned.iter().zip(&costs).zip(&mut grants).rev() {
            let looked = matches!(p.fill, FillLook::Looked { .. });
            let refused = looked && grant.detail != Detail::Full && cost.full_shade > SHADE_CUT_MAX;
            if let Some(full) = refused.then(|| pools.upgrade(*grant, cost)).flatten() {
                *grant = full;
            }
        }
        for (((p, grant), cost), (rough, simple)) in
            planned.iter().zip(grants).zip(&costs).zip(&priced)
        {
            let id = p.item.id;
            assert_eq!(p.grant, grant, "{name} {id}: {:?} for {cost:?}", p.fill);
            if let FillLook::Skipped { at_least } = p.fill {
                assert!(
                    at_least.bytes <= cost.full && at_least.shade <= cost.full_shade,
                    "{name} {id}: {at_least:?} is no lower bound of {cost:?}"
                );
            } else {
                assert_eq!(p.cost, *cost, "{name} {id}");
                assert_eq!(
                    price_rows(&p.rough, culls),
                    price_rows(rough, &table),
                    "{name} {id}"
                );
            }
            assert_eq!(
                price_rows(&p.simple, culls),
                price_rows(simple, &table),
                "{name} {id}"
            );
        }
    }

    /// The fixture boards; none reaches the fill limit at the views below.
    fn fixtures() -> [(&'static str, Board); 7] {
        [
            ("grid-1000", grid("grid-1000.board")),
            ("all kinds", all_kinds_board()),
            ("heads", heads_board()),
            ("freedraw", freedraw_board()),
            ("small stacked", stacked_hachure_boxes(1000)),
            ("limits", limits_board()),
            ("extremes", extremes_board()),
        ]
    }

    /// Pans in logical px, each from the view before it.
    const STEPS: [(f64, f64); 4] = [(0.0, 0.0), (60.0, 0.0), (-37.5, 60.0), (-400.0, 250.0)];

    /// Asserts `planned` took the routes, grants and costs the three steps give, worked out here
    /// from whole and cut prices computed fresh. `full` and `culls` are as in
    /// `assert_as_with_every_fill`. Returns how many items it cut.
    fn assert_as_the_three_steps(
        name: &str,
        planned: &[Planned<'_>],
        culls: &Culls,
        board: &Board,
        view: View,
        full: &mut PriceCache,
    ) -> usize {
        let clip = clip_of(view);
        let mut table = Culls::default();
        let sum = |costs: &mut dyn Iterator<Item = PathCost>| {
            costs.fold((0_u64, 0_u64), |(b, s), c| {
                (b.saturating_add(c.bytes), s.saturating_add(c.shade))
            })
        };
        let mut pools = Pools::default();
        let (mut cutting, mut cuts) = (true, 0);
        let mut wholes = Vec::new();
        let (mut above, mut wants) = (0, Vec::new());
        for p in planned.iter().rev() {
            let id = p.item.id;
            let sets = every_set(p, board, view, full, &mut table);
            let whole = full_cost(p, &sets);
            wholes.push(whole);
            let fills = list_sets(p.v.geometry, List::Fill);
            let mut lines = 0;
            let mut want = (Route::Whole, whole);
            let mut offered = whole;
            let (mut from_slot, mut refused_cut) = (false, None);
            if whole.natural == Detail::Full && !fills.is_empty() {
                lines = fills.len();
                let rest = &sets.0[lines..];
                let rest = sum(&mut rest.iter().map(|p| PathCost::new(p.bytes, p.shade)));
                if !pools.fits(rest.0, rest.1) {
                    // The outline alone does not fit, so the fill is never looked at.
                    (want.1.full, want.1.full_shade) = rest;
                    offered = want.1;
                    offered.natural = Detail::Simple;
                } else if (whole.full_shade > SHADE_WHOLE_MAX
                    || !pools.fits(whole.full, whole.full_shade))
                    && !within(item_reach(&p.v, view), clip)
                    && cutting
                {
                    let e = board.get(id).unwrap();
                    let at = hatch_cut::anchor(p.v.origin, view);
                    let cut = |s| hatch_cut::fresh_cut(s, e, p.v.origin, view).cost(at, clip);
                    let cut = sum(&mut fills.iter().map(cut));
                    let all = sum(&mut [cut, rest].iter().map(|c| PathCost::new(c.0, c.1)));
                    if pools.fits_cut(all.0, all.1) {
                        // Only while nothing is shaded does more than the pool fit.
                        let first = pools.fits(0, SHADE_MAX + 1);
                        from_slot = first && all.1 + SHADE_CUT_MAX > SHADE_MAX;
                        want.0 = Route::Cut;
                        (want.1.full, want.1.full_shade) = all;
                        offered = want.1;
                    } else {
                        cutting = false;
                        refused_cut = Some(all);
                    }
                }
            }
            let grant = if from_slot {
                pools.grant_from_slot(&offered)
            } else {
                pools.grant(&offered)
            };
            let refused = lines > 0 && offered.natural == Detail::Full;
            let refused = refused && grant.detail != Detail::Full;
            let may_raise = refused && whole.full_shade > SHADE_CUT_MAX;
            wants.push((want, grant, may_raise, refused_cut));
            // Every set that is not cut keeps the price and the kept lines it always had.
            let from = if p.route == Route::Cut { lines } else { 0 };
            if !matches!(p.fill, FillLook::Skipped { .. }) {
                assert_eq!(
                    price_rows(&p.rough[from..], culls),
                    price_rows(&sets.0[from..], &table),
                    "{name} {id}"
                );
            }
            assert_eq!(
                price_rows(&p.simple, culls),
                price_rows(&sets.1, &table),
                "{name} {id}"
            );
            above += usize::from(cuts == 0);
            cuts += usize::from(want.0 == Route::Cut);
        }
        // The slot's turn after the pass: whole while cheap, else the refused cut, else whole.
        let mut raised = None;
        for (i, (want, grant, may_raise, cut)) in wants.iter_mut().enumerate() {
            let whole = (want.1.full, want.1.full_shade);
            let cheap = (whole.1 <= SHADE_WHOLE_MAX).then_some((Route::Whole, whole));
            let cut = cut.map(|c| (Route::Cut, c));
            let forms = [cheap, cut, Some((Route::Whole, whole))];
            for (route, form) in forms.into_iter().flatten().filter(|_| *may_raise) {
                let mut cost = want.1;
                (cost.full, cost.full_shade) = form;
                if let Some(full) = pools.upgrade(*grant, &cost) {
                    (*want, *grant, raised) = ((route, cost), full, Some(i));
                }
            }
        }
        for (p, (want, grant, ..)) in planned.iter().rev().zip(&wants) {
            assert_eq!((p.route, p.cost), *want, "{name} {}", p.item.id);
            assert_eq!(p.grant, *grant, "{name} {}: {:?}", p.item.id, p.cost);
        }
        // Down to the first cut the frame is what whole prices alone would give, and that cut
        // item loses nothing by it, nor does the one the slot raised.
        wholes.reverse();
        let detail = |g: &Grant| match g.detail {
            Detail::Full => 2,
            Detail::Simple => 1,
            Detail::Dot | _ => 0,
        };
        let old = allocate(&wholes);
        for (i, (p, old)) in planned
            .iter()
            .rev()
            .zip(old.iter().rev())
            .take(above)
            .enumerate()
        {
            if raised == Some(i) {
                assert!(detail(&p.grant) > detail(old), "{name} {}", p.item.id);
            } else if p.route == Route::Cut {
                assert_eq!(i + 1, above, "{name}: only the last of these is cut");
                assert!(detail(&p.grant) >= detail(old), "{name} {}", p.item.id);
            } else {
                assert_eq!(p.grant, *old, "{name} {}", p.item.id);
            }
        }
        cuts
    }

    #[test]
    fn a_view_under_the_fill_limit_grants_and_paints_as_with_every_fill_priced() {
        let (mut fills, mut skipped, mut cut) = (0, 0, 0);
        for (name, board) in &fixtures() {
            let scene = Scene::build(board, &MEASURE);
            for (at, frame) in [FIT, ("zoom 30 on element", on_first_element), ZOOM] {
                let mut view = frame(&scene);
                let (mut prices, mut full) = (PriceCache::default(), PriceCache::default());
                let mut cuts = CutStore::default();
                full.begin(Key::new(scene.generation(), view.camera.zoom, view.scale));
                for (dx, dy) in STEPS {
                    view.camera.pan(dx, dy);
                    let hidden = BTreeSet::new();
                    let planned =
                        plan_cut(&scene, board, view, None, &hidden, &mut prices, &mut cuts);
                    let label = format!("{name} at {at} panned ({dx}, {dy})");
                    let total: u64 = looked(&planned).iter().sum();
                    assert!(total < FILL_SUBPATHS_MAX, "{label} looked at {total}");
                    let culls = prices.culls();
                    // At fit every fill is granted or refused whole, exactly as before.
                    if at == FIT.0 && (dx, dy) == (0.0, 0.0) {
                        assert_eq!(cuts.made(), 0, "{label} cut a fill");
                        assert_as_with_every_fill(&label, &planned, culls, board, view, &mut full);
                    } else {
                        cut += assert_as_the_three_steps(
                            &label, &planned, culls, board, view, &mut full,
                        );
                    }
                    fills += looked(&planned).len();
                    let skips = |p: &&Planned<'_>| matches!(p.fill, FillLook::Skipped { .. });
                    skipped += planned.iter().filter(skips).count();
                }
            }
        }
        assert!(
            fills > 0 && skipped > 0 && cut > 0,
            "{fills} looked at, {skipped} skipped, {cut} cut"
        );
    }

    /// `BOXES` stacked cross-hatched boxes under one small box, the first one shaded at fit.
    fn stack_under_a_small_box() -> Board {
        under_a_small_box(cross_hatched_boxes(BOXES, 4000))
    }

    fn under_a_small_box(mut board: Board) -> Board {
        let small = hachured_box(200).elements().next().unwrap().clone();
        let small = placemat_core::board::Element::new(
            placemat_core::board::ElementId::new("top").unwrap(),
            small.seed,
            small.z.clone(),
            small.kind.clone(),
        );
        board.insert(small).unwrap();
        board
    }

    #[test]
    fn a_warm_cache_looks_at_the_fills_a_fresh_one_does() {
        let stack = ("stack under a small box", stack_under_a_small_box());
        for (name, board) in fixtures().iter().chain([&stack]) {
            let scene = Scene::build(board, &MEASURE);
            for (at, frame) in [FIT, ZOOM_ON_ELEMENT] {
                let mut view = frame(&scene);
                let mut warm = PriceCache::default();
                for (dx, dy) in STEPS {
                    view.camera.pan(dx, dy);
                    let fills = |prices: &mut PriceCache| -> Vec<(u32, FillLook)> {
                        let planned = plan(&scene, board, view, None, &BTreeSet::new(), prices);
                        planned.iter().map(|p| (p.v.rank, p.fill)).collect()
                    };
                    let (warmed, fresh) = (fills(&mut warm), fills(&mut PriceCache::default()));
                    let looked = |fills: &[(u32, FillLook)]| -> Vec<u32> {
                        let seen = |f: &&(u32, FillLook)| matches!(f.1, FillLook::Looked { .. });
                        fills.iter().filter(seen).map(|f| f.0).collect()
                    };
                    assert_eq!(
                        looked(&warmed),
                        looked(&fresh),
                        "{name} at {at} panned ({dx}, {dy})"
                    );
                }
            }
        }
    }

    #[test]
    fn no_frame_of_a_pan_walks_more_than_the_fill_limit_and_one_fill() {
        let most = FILL_SUBPATHS_MAX + BOX_SUBPATHS;
        let boards = [
            ("stack", cross_hatched_boxes(BOXES, 4000)),
            ("stack under a small box", stack_under_a_small_box()),
        ];
        for (name, board) in &boards {
            let scene = Scene::build(board, &MEASURE);
            for times in [1.0, 4.0] {
                // A store with no room keeps no records, so each set prices whole; the bounds must
                // still hold.
                for (store, mut prices) in [
                    ("roomy", PriceCache::default()),
                    ("full", PriceCache::with_cap(0)),
                ] {
                    let mut view = fit_times(&scene, times);
                    plan(&scene, board, view, None, &BTreeSet::new(), &mut prices);
                    for step in 1..=8 {
                        view.camera.pan(60.0, 0.0);
                        let (planned, walked) = plan_counted(&scene, board, view, &mut prices);
                        let label = format!("{name} at {times}x fit, {store} store, step {step}");
                        let total: u64 = looked(&planned).iter().sum();
                        assert!(total < most, "{label}: looked at {total}");
                        assert!(walked < most, "{label}: walked {walked}");
                        assert_the_rule(&label, &planned);
                    }
                }
            }
        }
    }

    #[test]
    fn fills_priced_inside_the_canvas_walk_their_records_in_the_frame_they_cross() {
        let board = stack_under_a_small_box();
        let scene = Scene::build(&board, &MEASURE);
        let mut view = fitted(&scene);
        let mut prices = PriceCache::default();
        let (planned, _) = plan_counted(&scene, &board, view, &mut prices);
        let inside = looked(&planned);
        assert_eq!(inside.iter().filter(|&&n| n == BOX_SUBPATHS).count(), 13);
        assert_eq!(prices.records(), 0, "every set lies inside the canvas");
        view.camera.pan(0.0, 60.0);
        let (planned, walked) = plan_counted(&scene, &board, view, &mut prices);
        // The small box stays inside, so its fill is looked at from its entry alone.
        assert_eq!(looked(&planned), inside, "the pan looks at the same fills");
        assert_eq!(walked, 13 * BOX_SUBPATHS, "each box's fill once more");
        let (_, again) = plan_counted(&scene, &board, view, &mut prices);
        assert_eq!(again, 0, "and never again under the key");
    }

    /// A small hatched box beside the corner of `frames` large cross-hatched ones on top of it.
    fn hatched_under(frames: usize) -> Board {
        use placemat_core::board::{Boxed, Kind, Point as At, Size as Side};
        let mut board = cross_hatched_boxes(frames, 4000);
        let low = hachured_box(40).elements().next().unwrap().clone();
        let mut body = Boxed::new(At::new(-2110, -2060), Side::new(40, 40));
        if let Kind::Rect(b) = &low.kind {
            body.fill = b.fill;
        }
        // Equal z keys paint in id order, so "a" lies under every "c" box.
        let id = placemat_core::board::ElementId::new("a").unwrap();
        let low = placemat_core::board::Element::new(id, low.seed, low.z.clone(), Kind::Rect(body));
        board.insert(low).unwrap();
        board
    }

    /// The cut follows the view alone: a fill looked at in an earlier frame gets no pass.
    #[test]
    fn a_fill_cached_before_frames_cover_it_is_still_skipped() {
        let board = hatched_under(13);
        let scene = Scene::build(&board, &MEASURE);
        let mut view = fitted(&scene);
        let mut prices = PriceCache::default();
        view.camera = Camera::new((-2150.0, -2072.0), 10.0);
        let first = plan(&scene, &board, view, None, &BTreeSet::new(), &mut prices);
        assert_eq!(first.len(), 1, "only the small box is in view");
        assert_eq!(looked(&first).len(), 1);
        view.camera = Camera::new((-2120.0, -2072.0), 10.0);
        let warm = plan(&scene, &board, view, None, &BTreeSet::new(), &mut prices);
        assert!(
            matches!(warm[0].fill, FillLook::Skipped { .. }),
            "{:?}",
            warm[0].fill
        );
    }

    /// The accepted difference: enough finely hatched frames on top use up the fill limit, and a
    /// shape under them shows its plain outline where every fill priced would keep its hatching.
    #[test]
    fn a_shape_under_many_hatched_frames_loses_its_hatching() {
        for (frames, want) in [(12, Detail::Full), (13, Detail::Simple)] {
            let board = hatched_under(frames);
            let scene = Scene::build(&board, &MEASURE);
            let mut view = fitted(&scene);
            // The whole small box and 8 units of the frames' corner, where few lines are priced.
            view.camera = Camera::new((-2120.0, -2072.0), 10.0);
            let mut prices = PriceCache::default();
            let planned = plan(&scene, &board, view, None, &BTreeSet::new(), &mut prices);
            let low = &planned[0];
            assert_eq!(low.v.id.as_str(), "a", "the small box is the lowest");
            assert_eq!(looked(&planned)[..frames], vec![BOX_SUBPATHS; frames]);
            assert_eq!(low.grant.detail, want, "under {frames} frames");
            assert_the_rule("hatched under frames", &planned);
            // With every fill priced it keeps its hatching under either count.
            let mut full = PriceCache::default();
            full.begin(Key::new(scene.generation(), view.camera.zoom, view.scale));
            let mut culls = Culls::default();
            let costs: Vec<Cost> = planned
                .iter()
                .map(|p| full_cost(p, &every_set(p, &board, view, &mut full, &mut culls)))
                .collect();
            assert_eq!(allocate(&costs)[0].detail, Detail::Full, "{frames} frames");
        }
    }

    /// Runs `row` on every large stack of each of `counts` shapes, at five zooms and both scales,
    /// with the row's name.
    fn each_stack(counts: &[usize], mut row: impl FnMut(&str, &Scene, &Board, View)) {
        let kinds = [(10, false), (10, true), (1, false)];
        for (&count, (tenths, under)) in counts.iter().flat_map(|c| kinds.map(|kind| (c, kind))) {
            let mut board = Board::new();
            // A board holds at most 10,000 elements, and the small box is one of them.
            let boxes = if under { count - 1 } else { count };
            for e in cross_hatched_boxes(boxes, 4000).elements() {
                let mut e = e.clone();
                e.stroke.width = tenths;
                board.insert(e).unwrap();
            }
            let mut stack = format!("{count}");
            if under {
                board = under_a_small_box(board);
                stack += " under a small box";
            }
            let scene = Scene::build(&board, &MEASURE);
            for scale in [1.0, 2.0] {
                let mut at_max = at_max_zoom(&scene);
                at_max.scale = scale;
                let zooms = [1.0, 2.0, 4.0, 8.0].map(|times| {
                    let mut view = fit_times(&scene, times);
                    view.scale = scale;
                    (format!("{times}x fit"), view)
                });
                for (at, view) in zooms.into_iter().chain([("zoom 30".to_owned(), at_max)]) {
                    let stroke = f64::from(tenths) / 10.0;
                    let name = format!("{stack} stroke {stroke:.1} {at} x{scale}");
                    row(&name, &scene, &board, view);
                }
            }
        }
    }

    /// Plans of large stacked fills in release, fresh and the worst of eight pan steps, with a second
    /// item beside the slot's payer off, on and off again. Only arms within one process compare: two
    /// processes of the same build differ by more than what is looked for.
    #[test]
    #[ignore = "a timing table, not a check; run in release"]
    fn bench_stacked_plans() {
        let ms = |t: Instant| t.elapsed().as_secs_f64() * 1e3;
        each_stack(&[1_000, 10_000], |name, scene, board, from| {
            let (mut fresh, mut worst) = ([const { Vec::new() }; 3], [const { Vec::new() }; 3]);
            let mut full: [Vec<usize>; 3] = Default::default();
            // The order of the arms turns each round, and only the first five pan as well.
            for (round, i) in (0..9).flat_map(|round| (0..3).map(move |i| (round, i))) {
                let arm = (i + round) % 3;
                let run = || {
                    let (mut view, mut prices) = (from, PriceCache::default());
                    let (mut times, mut hatched) = (Vec::new(), Vec::new());
                    for _ in 0..if round < 5 { 9 } else { 1 } {
                        let start = Instant::now();
                        let planned = plan(scene, board, view, None, &BTreeSet::new(), &mut prices);
                        times.push(ms(start));
                        let at_full = planned.iter().filter(|p| p.grant.detail == Detail::Full);
                        hatched.push(at_full.count());
                        view.camera.pan(60.0, 0.0);
                    }
                    (times, hatched)
                };
                let (times, hatched) = if arm == 1 {
                    run()
                } else {
                    slot_price::without_sharing(run)
                };
                fresh[arm].push(times[0]);
                if round < 5 {
                    worst[arm].push(times[1..].iter().copied().fold(0.0, f64::max));
                }
                if round == 0 {
                    full[arm] = hatched;
                } else {
                    assert!(full[arm].starts_with(&hatched), "{name}: round {round}");
                }
            }
            println!("ARMS {name} | fresh {fresh:.3?} | worst {worst:.3?} | full {full:?}");
        });
    }

    /// Plans every stack of 10,000 shapes `FRESH_PLANS` times, each time afresh. It times nothing:
    /// two runs with different numbers differ by the plans alone, which is how to count them.
    #[test]
    #[ignore = "a load to count instructions of, not a check; run in release"]
    fn repeat_fresh_plans() {
        let plans: usize = std::env::var("FRESH_PLANS").unwrap().parse().unwrap();
        let mut rows = 0;
        each_stack(&[10_000], |_, scene, board, view| {
            rows += 1;
            for _ in 0..plans {
                let mut prices = PriceCache::default();
                let planned = plan(scene, board, view, None, &BTreeSet::new(), &mut prices);
                std::hint::black_box(planned);
            }
        });
        println!("FRESH {rows} rows, {plans} plans each");
    }

    /// Plans one frame of an outline scene and returns it with the fills it built and their
    /// subpaths.
    fn plan_built<'a>(
        scene: &'a Scene,
        board: &Board,
        view: View,
        prices: &mut PriceCache,
        fills: &mut FillStore,
    ) -> (Vec<Planned<'a>>, (usize, u64)) {
        let before = fills.built();
        let (hidden, mut cuts) = (BTreeSet::new(), CutStore::default());
        let planned = super::plan(
            scene,
            board,
            view,
            None,
            &hidden,
            &mut Previews::default(),
            prices,
            fills,
            &mut cuts,
        );
        let after = fills.built();
        (planned, (after.0 - before.0, after.1 - before.1))
    }

    #[test]
    fn a_frame_builds_only_the_fills_it_looks_at_and_each_once() {
        let board = cross_hatched_boxes(BOXES, 4000);
        let scene = Scene::outline(&board, &MEASURE);
        let (mut prices, mut fills) = (PriceCache::default(), FillStore::default());
        let at_fit = fitted(&scene);
        let (planned, built) = plan_built(&scene, &board, at_fit, &mut prices, &mut fills);
        assert_eq!(looked(&planned), [BOX_SUBPATHS; 13]);
        assert_eq!(built, (13, 13 * BOX_SUBPATHS), "up to the limit");
        // All it looks at now is held.
        let mut view = fit_times(&scene, 4.0);
        let (planned, built) = plan_built(&scene, &board, view, &mut prices, &mut fills);
        assert_eq!(looked(&planned), [BOX_SUBPATHS; 13]);
        assert_eq!(built, (0, 0));
        assert!(planned[0].lines.is_none(), "the skipped box has no lines");
        for step in 1..=4 {
            view.camera.pan(60.0, 0.0);
            let (_, built) = plan_built(&scene, &board, view, &mut prices, &mut fills);
            assert_eq!(built, (0, 0), "pan step {step}");
        }
    }

    #[test]
    fn a_cold_frame_builds_no_more_than_the_fill_limit_and_one_fill() {
        let boards = [
            ("stack", cross_hatched_boxes(BOXES, 4000)),
            ("stack under a small box", stack_under_a_small_box()),
        ];
        for (name, board) in &boards {
            let scene = Scene::outline(board, &MEASURE);
            for times in [1.0, 4.0] {
                let mut view = fit_times(&scene, times);
                // A store with no room drops every fill the next frame does not look at.
                for (room, mut fills) in [
                    ("roomy", FillStore::default()),
                    ("full", FillStore::with_cap(0)),
                ] {
                    let mut prices = PriceCache::default();
                    for step in 0..=4 {
                        let before = FILL_WALKED.with(std::cell::Cell::get);
                        let (planned, (_, built)) =
                            plan_built(&scene, board, view, &mut prices, &mut fills);
                        let walked = FILL_WALKED.with(std::cell::Cell::get) - before;
                        let label = format!("{name} at {times}x fit, {room} store, step {step}");
                        let total: u64 = looked(&planned).iter().sum();
                        let most = FILL_SUBPATHS_MAX + BOX_SUBPATHS;
                        assert!(total < most, "{label}: looked at {total}");
                        assert!(built <= total, "{label}: built {built} of {total}");
                        assert!(walked <= total, "{label}: walked {walked} of {total}");
                        assert_the_rule(&label, &planned);
                        view.camera.pan(60.0, 0.0);
                    }
                }
            }
        }
    }

    #[test]
    fn a_fill_that_fails_leaves_the_rough_outline_and_counts_once() {
        let board = cross_hatched_boxes(16, 4000);
        let scene = Scene::outline(&board, &MEASURE);
        let (mut prices, mut fills) = (PriceCache::default(), FillStore::default());
        for v in scene.visible(scene.bounds().unwrap()) {
            fills.doom(v.fill.unwrap());
        }
        // At 4x fit the outlines lie off the canvas and cost nothing, so only the limit stops it.
        let view = fit_times(&scene, 4.0);
        let tries = (FILL_SUBPATHS_MAX / FAILED_SUBPATHS) as usize;
        for (frame, tried) in [tries, 16 - tries, 0].into_iter().enumerate() {
            let (planned, built) = plan_built(&scene, &board, view, &mut prices, &mut fills);
            assert_eq!(built, (0, 0));
            assert_eq!(
                looked(&planned),
                vec![FAILED_SUBPATHS; tried],
                "frame {frame}"
            );
            assert_the_rule(&format!("failing fills, frame {frame}"), &planned);
        }
        let at_fit = fitted(&scene);
        let (planned, _) = plan_built(&scene, &board, at_fit, &mut prices, &mut fills);
        let top = planned.last().unwrap();
        assert_eq!(
            (top.fill, top.grant.detail),
            (FillLook::Absent, Detail::Full)
        );
        let painted: Vec<_> = top
            .sets()
            .enumerate()
            .map(|(i, s)| (s.kind, top.slot(i)))
            .collect();
        let slot = Some((top.v.rank, List::Rough, 0));
        assert_eq!(painted, [(SetKind::Stroke, slot)], "its rough outline");
    }

    /// Asserts an outline scene's frame grants, prices and paints what the full scene's does.
    fn assert_as_the_full_scene(
        name: &str,
        (outline, culls): (&[Planned<'_>], &Culls),
        (full, table): (&[Planned<'_>], &Culls),
    ) {
        assert_eq!(outline.len(), full.len(), "{name}");
        for (a, b) in outline.iter().zip(full) {
            let id = a.v.id;
            assert_eq!((id, a.grant, a.fill), (b.v.id, b.grant, b.fill), "{name}");
            assert_eq!(a.cost, b.cost, "{name} {id}");
            for (a, b) in [(&a.rough, &b.rough), (&a.simple, &b.simple)] {
                assert_eq!(price_rows(a, culls), price_rows(b, table), "{name} {id}");
            }
            // Not `assert_eq`, which would print every op.
            assert!(a.sets().eq(b.sets()), "{name} {id}: other sets painted");
            let slots = |p: &Planned<'_>| -> Vec<Option<Slot>> {
                (0..p.sets().count()).map(|i| p.slot(i)).collect()
            };
            assert_eq!(slots(a), slots(b), "{name} {id}");
        }
    }

    #[test]
    fn an_outline_scene_paints_what_the_full_scene_does() {
        let stacks = [
            ("stack", cross_hatched_boxes(BOXES, 4000)),
            ("stack under a small box", stack_under_a_small_box()),
        ];
        let mut fills = 0;
        for (name, board) in fixtures().iter().chain(&stacks) {
            let (outline, full) = (
                Scene::outline(board, &MEASURE),
                Scene::build(board, &MEASURE),
            );
            let mut store = FillStore::default();
            for (at, frame) in [FIT, ("zoom 30 on element", on_first_element), ZOOM] {
                let mut view = frame(&full);
                let (mut prices, mut every) = (PriceCache::default(), PriceCache::default());
                for (dx, dy) in STEPS {
                    view.camera.pan(dx, dy);
                    let (a, _) = plan_built(&outline, board, view, &mut prices, &mut store);
                    let b = plan(&full, board, view, None, &BTreeSet::new(), &mut every);
                    let label = format!("{name} at {at} panned ({dx}, {dy})");
                    assert_as_the_full_scene(&label, (&a, prices.culls()), (&b, every.culls()));
                    fills += a.iter().filter(|p| p.lines.is_some()).count();
                }
            }
        }
        assert!(fills > 500, "only {fills} fills came from the store");
    }

    #[test]
    fn a_dropped_fill_is_built_again_before_its_records_are_walked() {
        let board = hachured_box(1000);
        let scene = Scene::outline(&board, &MEASURE);
        let full = Scene::build(&board, &MEASURE);
        let key = scene.visible(scene.bounds().unwrap()).next().unwrap().fill;
        let key = key.unwrap();
        let mut view = fitted(&scene);
        let (mut prices, mut fills) = (PriceCache::default(), FillStore::with_cap(0));
        let (_, built) = plan_built(&scene, &board, view, &mut prices, &mut fills);
        assert_eq!(built.0, 1);
        assert!(
            fills.holds(&key),
            "a fill the frame looked at stays, cap or not"
        );
        assert_eq!(prices.records(), 0, "the box lies inside the canvas");
        view.camera.pan(1.0e5, 0.0);
        let (planned, _) = plan_built(&scene, &board, view, &mut prices, &mut fills);
        assert!(planned.is_empty(), "nothing in view");
        assert!(!fills.holds(&key), "the next frame drops it");
        // Its price is still cached, and the box now crosses the edge for the first time.
        view.camera.pan(-1.0e5 + 500.0, 0.0);
        let (again, built) = plan_built(&scene, &board, view, &mut prices, &mut fills);
        assert_eq!(built.0, 1, "built again");
        assert!(prices.records() > 0, "and walked for its records");
        let mut every = PriceCache::default();
        let want = plan(&full, &board, view, None, &BTreeSet::new(), &mut every);
        assert_as_the_full_scene("back", (&again, prices.culls()), (&want, every.culls()));
    }

    #[test]
    fn a_move_a_recolour_and_an_undo_build_no_fill_and_a_restyle_does() {
        use placemat_core::board::Kind;
        let before = hachured_box(1000);
        let id = before.elements().next().unwrap().id.clone();
        let edited = |edit: &dyn Fn(&mut BoardItem)| {
            let mut e = before.get(&id).unwrap().clone();
            edit(&mut e);
            let mut board = Board::new();
            board.insert(e).unwrap();
            board
        };
        let moved = edited(&|e| {
            if let Kind::Rect(b) = &mut e.kind {
                b.at.x += 90;
            }
        });
        let recoloured = edited(&|e| {
            if let Kind::Rect(b) = &mut e.kind {
                b.fill = Fill::Colour {
                    colour: Colour::rgb(1, 2, 3),
                    style: FillStyle::Hachure,
                };
            }
        });
        let restyled = edited(&|e| e.stroke.width += 10);
        let mut scene = Scene::outline(&before, &MEASURE);
        let view = fitted(&scene);
        let (mut prices, mut fills) = (PriceCache::default(), FillStore::default());
        for (name, board, builds) in [
            ("opened", &before, 1),
            ("moved", &moved, 0),
            ("undone", &before, 0),
            ("recoloured", &recoloured, 0),
            ("restyled", &restyled, 1),
            ("undone again", &before, 0),
        ] {
            scene.invalidate(board, &MEASURE, &id);
            let (planned, (built, _)) = plan_built(&scene, board, view, &mut prices, &mut fills);
            assert_eq!(built, builds, "{name}");
            let full = Scene::build(board, &MEASURE);
            assert!(
                planned[0].sets().eq(&full
                    .visible(full.bounds().unwrap())
                    .next()
                    .unwrap()
                    .geometry
                    .rough),
                "{name}: paints the full build's sets"
            );
        }
    }

    /// Opening and the coldest frames of heavy and dense boards with fills built on demand, in
    /// release: the outline scene, the prebuild, then the worst plan of a fit, zoomed or panned
    /// view with an empty store.
    #[test]
    #[ignore = "a timing table, not a check; run in release"]
    fn bench_fills_on_demand() {
        use placemat_core::board::{Boxed, Kind, Point as At, Size as Side, ZKey};
        let ms = |t: Instant| t.elapsed().as_secs_f64() * 1e3;
        let restyled = |board: Board, edit: &dyn Fn(&mut BoardItem)| {
            let mut out = Board::new();
            for e in board.elements() {
                let mut e = e.clone();
                edit(&mut e);
                out.insert(e).unwrap();
            }
            out
        };
        let thin = |e: &mut BoardItem| e.stroke.width = 1;
        let ellipse = |e: &mut BoardItem| {
            if let Kind::Rect(b) = &e.kind {
                e.kind = Kind::Ellipse(b.clone());
            }
        };
        // `count` cross-hatched boxes and ellipses of 100 to 400 units on a 450-unit pitch.
        let dense = |count: usize| {
            let mut board = Board::new();
            let across = (count as f64).sqrt().ceil() as i32;
            for (i, e) in (0..).zip(cross_hatched_boxes(count, 100).elements()) {
                let mut e = e.clone();
                let side = |k: i32| 100 + (i * k) % 301;
                let mut b = Boxed::new(
                    At::new(i % across * 450, i / across * 450),
                    Side::new(side(37), side(91)),
                );
                if let Kind::Rect(old) = &e.kind {
                    b.fill = old.fill;
                }
                e.z = ZKey::new("a1").unwrap();
                e.kind = if i % 2 == 0 {
                    Kind::Rect(b)
                } else {
                    Kind::Ellipse(b)
                };
                board.insert(e).unwrap();
            }
            board
        };
        let stack = |count| cross_hatched_boxes(count, 4000);
        let boards = [
            ("1,000 stack, stroke 1", stack(1_000)),
            ("1,000 stack, stroke 0.1", restyled(stack(1_000), &thin)),
            ("10,000 stack, stroke 1", stack(10_000)),
            ("10,000 stack, stroke 0.1", restyled(stack(10_000), &thin)),
            ("1,000 ellipses, stroke 1", restyled(stack(1_000), &ellipse)),
            (
                "10,000 ellipses, stroke 1",
                restyled(stack(10_000), &ellipse),
            ),
            ("1,000 dense", dense(1_000)),
            ("3,000 dense", dense(3_000)),
            ("10,000 dense", dense(10_000)),
            ("grid-10000", grid("grid-10000.board")),
        ];
        for (name, board) in &boards {
            let start = Instant::now();
            let scene = Scene::outline(board, &MEASURE);
            let outline = ms(start);
            let start = Instant::now();
            let ready = FillStore::prebuilt(&scene, crate::viewer::fills::PREBUILD_MAX_BYTES);
            let prebuild = ms(start);
            let mut opened = ready.clone();
            let start = Instant::now();
            plan_built(
                &scene,
                board,
                fitted(&scene),
                &mut PriceCache::default(),
                &mut opened,
            );
            let first = ms(start);
            println!(
                "FILLS {name} | outline {outline:.1} ms, prebuild {prebuild:.1} ms {:.1} MiB, \
                 first plan {first:.1} ms building {}",
                ready.bytes() as f64 / f64::from(1 << 20),
                opened.built().1 - ready.built().1
            );
            for times in [1.0, 2.0, 4.0, 8.0, 1e3] {
                let mut view = fit_times(&scene, times);
                let mut frames = Vec::new();
                for _ in 0..5 {
                    let (mut prices, mut fills) = (PriceCache::default(), FillStore::default());
                    let start = Instant::now();
                    let (_, built) = plan_built(&scene, board, view, &mut prices, &mut fills);
                    frames.push((ms(start), built.1));
                }
                frames.sort_by(|a, b| a.0.total_cmp(&b.0));
                let (cold, built) = frames[2];
                let (mut prices, mut fills) = (PriceCache::default(), FillStore::default());
                let mut pan = 0.0_f64;
                plan_built(&scene, board, view, &mut prices, &mut fills);
                for _ in 0..8 {
                    view.camera.pan(60.0, 0.0);
                    let start = Instant::now();
                    plan_built(&scene, board, view, &mut prices, &mut fills);
                    pan = pan.max(ms(start));
                }
                println!(
                    "FILLS {name} {times}x fit | cold {cold:.1} ms building {built}, worst pan \
                     {pan:.1} ms"
                );
            }
        }
    }
}
