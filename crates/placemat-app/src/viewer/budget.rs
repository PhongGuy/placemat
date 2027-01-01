//! The per-frame instance budget: how much detail and which labels a frame can afford before
//! GPUI's instance buffer overflows.

use placemat_core::scene::{Detail, Label, Rect, round_caps};

/// The most label glyphs one frame paints: 7 MiB of 112-byte sprites.
pub const GLYPHS_MAX: usize = 65_536;
/// The estimated path bytes one frame paints: half of GPUI's 128 MiB instance cap, so paths,
/// glyphs, dots and chrome together still leave headroom for the estimate's tile count.
pub const PATH_BYTES_MAX: u64 = 64 << 20;
/// The most curves one flattened line segment becomes once stroked with bevel joins: two
/// offset lines, the outer bevel and the inner pivot pair.
pub const CURVES_PER_SEGMENT: u64 = 5;
/// The most curves each open subpath adds once stroked with butt caps: two cap lines and the
/// close. Round caps cost [`round_cap_curves`] each instead.
pub const CURVES_PER_SUBPATH: u64 = 3;

/// The shade pool every item of a frame shares, in curve-pixel evaluations, calibrated against GPU
/// time. The slot of [`SHADE_SOLO_MAX`] comes beside it, for one item.
// Largest pool whose frames stay under 8 ms of GPU time at p95 on the dev GPU; see docs/research/2026-12-15-shade-calibration.md.
pub const SHADE_MAX: u64 = 1 << 29;
/// The slot beside the pool: the shade one item a frame may take, so a large shape keeps its detail
/// and the shapes beneath it theirs. It pays for the first shaded item when the pool cannot, or
/// would keep less than [`SHADE_CUT_MAX`] after its cut; else for one item raised after the pass.
// The largest cap measured, not a limit: one-shape frames met the GPU target at it; see docs/research/2026-12-15-shade-calibration.md.
pub const SHADE_SOLO_MAX: u64 = 1 << 33;
/// The most shade a fill that fits may charge and still be painted whole without trying it cut
/// to the canvas.
pub const SHADE_WHOLE_MAX: u64 = 1 << 32;
/// The most shade a cut item may take from the ordinary pool, an eighth of it, so one cut never
/// leaves the outlines under it without shade. Only a cut that is the frame's first shaded item
/// may take more, and then it leaves the pool this much or the slot pays. Also the floor for a
/// raise after the pass: an item whose whole charge is at most this is never raised.
pub const SHADE_CUT_MAX: u64 = 1 << 26;
/// The most the cuts in the free slot, one item's or two items' together, may charge it when
/// priced by [`cut_slot_shade`]. In units of that price, so never compared with
/// [`SHADE_SOLO_MAX`] or charged to the pool.
pub const SHADE_SLOT_CUT_MAX: u64 = 6_400_000_000;
/// The most [`cut_line_shade`] those cuts may add up to on that price, one item's or two items'
/// together. GPU time follows the length of line drawn, which the evaluations alone do not bound.
pub const SHADE_SLOT_LINE_MAX: u64 = 1 << 31;

/// The most path bytes a frame may hold once a second item is raised beside the slot's payer.
pub const SHARE_BYTES_MAX: u64 = 48 << 20;

/// The fill subpaths one frame looks at before it looks at no further fill.
// Keeps the worst stacked boards interactive and cost no ordinary view a fill; see docs/research/2026-12-24-fill-limit-probe.md.
pub const FILL_SUBPATHS_MAX: u64 = 70_000;

/// Glyph slots one tag's background quad is charged: two 112-byte sprites hold a 160-byte quad.
pub const QUAD_GLYPHS: usize = 2;

/// Glyph slots one marked char is charged: a wave span is one underline instance, and a
/// label never has more spans than marked chars.
pub const MARK_GLYPHS: usize = 1;

/// A label's glyph sprites: its stored count of chars that are not blank, one sprite each, plus
/// [`QUAD_GLYPHS`] for each tag's background quad and [`MARK_GLYPHS`] for each marked char.
pub fn label_cost(label: &Label) -> usize {
    let tags = label
        .lines
        .iter()
        .map(|l| l.hidden.len())
        .fold(0, usize::saturating_add);
    label
        .glyphs()
        .saturating_add(tags.saturating_mul(QUAD_GLYPHS))
        .saturating_add(label.marks().saturating_mul(MARK_GLYPHS))
}

/// The most curves a filled cubic of control polygon `len_px` logical pixels becomes.
pub fn cubic_curves(len_px: f32) -> u64 {
    // GPUI (through lyon) splits a cubic into ceil(cbrt(|d| / (sqrt(432) * 0.25)))
    // quadratics, |d| at most twice the polygon, and each into at most three monotone pieces.
    const TOLERANCE_PX: f64 = 0.25;
    let quads = (2.0 * f64::from(len_px) / (432.0_f64.sqrt() * TOLERANCE_PX))
        .cbrt()
        .ceil();
    if !quads.is_finite() {
        return u64::MAX;
    }
    (quads as u64).saturating_add(1).saturating_mul(3)
}

/// The most curves one round cap of a stroke `width` logical px wide becomes: tiny-skia draws it
/// as two quarter conics, each cut into 2^p quadratics, which GPUI splits into monotone pieces.
/// u64::MAX when `width` is not finite.
pub fn round_cap_curves(width: f32) -> u64 {
    if !width.is_finite() {
        return u64::MAX;
    }
    // tiny-skia 0.12 picks p from a quarter circle's flatness error, quartering it per step up
    // to four steps; the 0.1% margin covers its f32 rounding picking a larger power.
    let mut error = 0.0303301 * f64::from(width) * 1.001;
    let mut p = 0;
    for _ in 0..4 {
        if error <= 0.25 {
            break;
        }
        error /= 4.0;
        p += 1;
    }
    let p = p.max(1);
    2 * ((1 << p) + 2)
}

/// The most curves a stroked set of `segments` flattened line segments in `subpaths` subpaths
/// becomes, cut into `dashes` dash periods (0 when solid), with round caps when
/// `round_caps(width)`; `width` in logical px as stroked.
pub fn stroke_curves(segments: u64, subpaths: u64, dashes: f32, width: f32) -> u64 {
    if !dashes.is_finite() {
        return u64::MAX;
    }
    let pieces = dash_pieces(subpaths, dashes);
    // Every end, a subpath's or a dash's, costs its two caps and the close.
    let per_end = if round_caps(width) {
        round_cap_curves(width).saturating_mul(2).saturating_add(1)
    } else {
        CURVES_PER_SUBPATH
    };
    CURVES_PER_SEGMENT
        .saturating_mul(segments.saturating_add(pieces))
        .saturating_add(per_end.saturating_mul(subpaths.saturating_add(pieces)))
}

/// The dashes a dashed stroke may start: each dash starts a subpath and may cut a segment in
/// two, and a subpath may also open on a partial dash. 0 when solid.
fn dash_pieces(subpaths: u64, dashes: f32) -> u64 {
    if dashes > 0.0 {
        (f64::from(dashes).ceil() as u64).saturating_add(subpaths)
    } else {
        0
    }
}

/// The L1 length of a stroke's outline in device pixels, for the grid lines it crosses: both
/// offset sides of the centre line `l1`, plus up to three `width`-long lines per join (bevel
/// and inner pivot pair) and per subpath (two caps, each at most sqrt(2) width in L1). The cap
/// term is 4 `width` per end when `round` (a semicircle's L1 is 2 widths), else 3.
pub fn stroke_l1(
    l1: f64,
    width: f64,
    segments: u64,
    subpaths: u64,
    dashes: f32,
    round: bool,
) -> f64 {
    let pieces = dash_pieces(subpaths, dashes) as f64;
    let joins = segments as f64 + pieces;
    let ends = subpaths as f64 + pieces;
    let per_end = if round { 4.0 } else { 3.0 };
    2.0 * l1 + width * (3.0 * joins + per_end * ends)
}

/// The most cells GPUI's binner lays over one path.
const GRID_CELLS_MAX: f64 = 4096.0;

/// The smallest cell size GPUI's binner may choose for a `w` by `h` device-pixel path.
pub fn cell_min(w: f64, h: f64) -> f64 {
    // GPUI's `cell_size` starts here and only ever picks this size or a larger one.
    let cells = |c: f64| ((w / c).floor() + 1.0) * ((h / c).floor() + 1.0);
    let mut c = 16.0;
    while cells(c) > GRID_CELLS_MAX && c.is_finite() {
        c *= 2.0;
    }
    c
}

/// A set's price: its instance bytes and its shade in curve-pixel evaluations.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PathCost {
    /// Estimated instance bytes.
    pub bytes: u64,
    /// Estimated curve-pixel evaluations.
    pub shade: u64,
}

impl PathCost {
    /// The price of a set that cannot be priced: both pools overflow.
    pub const MAX: PathCost = PathCost {
        bytes: u64::MAX,
        shade: u64::MAX,
    };

    /// A price of `bytes` instance bytes and `shade` evaluations.
    pub fn new(bytes: u64, shade: u64) -> Self {
        Self { bytes, shade }
    }
}

/// The estimated price of a path of `curves` curves spanning `bounds` (device pixels, L1
/// length `l1`) painted under `clip`; [`PathCost::MAX`] when any input is not finite.
pub fn path_cost(curves: u64, bounds: Rect, l1: f64, clip: Rect) -> PathCost {
    let all = [bounds.x0, bounds.y0, bounds.x1, bounds.y1, l1];
    if !all.iter().all(|v| v.is_finite()) {
        return PathCost::MAX;
    }
    // Every curve is listed in the cells it crosses, uploaded whether visible or not; only
    // the tiles inside the clip survive, and never more than the grid holds. The listing
    // margin is checked against GPUI's own binning by element.rs's `assert_binned_within`.
    let c = cell_min(bounds.width(), bounds.height());
    let listings = (curves as f64) * 3.0 + (l1 / c).ceil();
    let span = |lo: f64, hi: f64, clip_lo: f64, clip_hi: f64| {
        let (a, b) = (lo.max(clip_lo), hi.min(clip_hi));
        if a > b || (a == b && lo < hi) {
            0.0
        } else {
            ((b - lo) / c).floor() - ((a - lo) / c).floor() + 1.0
        }
    };
    let tiles = (span(bounds.x0, bounds.x1, clip.x0, clip.x1)
        * span(bounds.y0, bounds.y1, clip.y0, clip.y1))
    .min(GRID_CELLS_MAX);
    let bytes = 112.0 + 40.0 * listings + 56.0 * tiles;
    let bytes = if bytes.is_finite() {
        bytes as u64
    } else {
        u64::MAX
    };
    let br = bracket(curves, bounds.width(), bounds.height(), l1, 0.0);
    PathCost::new(bytes, shade(curves, bounds, l1, clip, 0.0, br))
}

/// How far, in device px, a box priced from a cache may sit from the one a fresh walk finds.
pub const NEAR_PX: f64 = 1.0;

/// An upper bound on `path_cost(curves, b, l1, clip)` for every box `b` whose edges each lie
/// within [`NEAR_PX`] of `bounds`'s; [`PathCost::MAX`] when any input is not finite.
pub fn path_cost_near(curves: u64, bounds: Rect, l1: f64, clip: Rect) -> PathCost {
    let br = bracket(curves, bounds.width(), bounds.height(), l1, NEAR_PX);
    path_cost_near_in(curves, bounds, l1, clip, br)
}

/// [`path_cost_near`] with a bracket computed earlier for this box's size, so a cached set
/// prices without re-running the cell search.
pub fn path_cost_near_in(
    curves: u64,
    bounds: Rect,
    l1: f64,
    clip: Rect,
    bracket: Option<Bracket>,
) -> PathCost {
    let all = [bounds.x0, bounds.y0, bounds.x1, bounds.y1, l1];
    if !all.iter().all(|v| v.is_finite()) {
        return PathCost::MAX;
    }
    let n = NEAR_PX;
    // The narrowest box in reach picks the finest cell, which lists and tiles the most.
    let c = cell_min(
        (bounds.width() - 2.0 * n).max(0.0),
        (bounds.height() - 2.0 * n).max(0.0),
    );
    let listings = (curves as f64) * 3.0 + (l1 / c).ceil();
    // Any box in reach lies in the grown one.
    let tiles = (near_span(bounds.x0 - n, bounds.x1 + n, clip.x0, clip.x1, c)
        * near_span(bounds.y0 - n, bounds.y1 + n, clip.y0, clip.y1, c))
    .min(GRID_CELLS_MAX);
    let bytes = 112.0 + 40.0 * listings + 56.0 * tiles;
    let bytes = if bytes.is_finite() {
        bytes as u64
    } else {
        u64::MAX
    };
    PathCost::new(bytes, shade(curves, bounds, l1, clip, n, bracket))
}

/// The most `c` cells inside `clip_lo..clip_hi` that a grid over any box within `lo..hi` spans:
/// floor(len / c) + 2 wherever the grid starts, never more than the box's own grid holds.
fn near_span(lo: f64, hi: f64, clip_lo: f64, clip_hi: f64, c: f64) -> f64 {
    let (a, b) = (lo.max(clip_lo), hi.min(clip_hi));
    if a > b {
        0.0
    } else {
        (((b - a) / c).floor() + 2.0).min(((hi - lo) / c).floor() + 1.0)
    }
}

/// GPUI's binner margin: it grows a path's box by this much a side before sizing its grid.
pub const MARGIN_PX: f64 = 0.5 + 1.0 / 256.0;

/// How far, in device px, a subpath box may miss the clip and still be painted: GPUI's binner
/// margin plus one pixel of anti-aliased coverage.
pub const CULL_PX: f64 = MARGIN_PX + 1.0;

/// The power-of-two cells GPUI may pick for every box within some reach of a priced one,
/// as base-2 exponents: cells from `2^lo` to `2^hi` px.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bracket {
    /// The exponent of the finest cell.
    pub lo: u16,
    /// The exponent of the coarsest cell.
    pub hi: u16,
}

impl Bracket {
    /// The bracket of cells `2^lo` to `2^hi` px.
    pub fn new(lo: u16, hi: u16) -> Self {
        Self { lo, hi }
    }

    /// The finest cell, `2^lo` px.
    pub fn lo_cell(self) -> f64 {
        2.0_f64.powi(i32::from(self.lo))
    }

    /// The coarsest cell, `2^hi` px.
    pub fn hi_cell(self) -> f64 {
        2.0_f64.powi(i32::from(self.hi))
    }
}

/// The base-2 exponent of a cell, an exact power of two of at least 1 px; None when the cell is
/// not finite or below 1 px.
fn cell_exponent(c: f64) -> Option<u16> {
    if !c.is_finite() || c < 1.0 {
        return None;
    }
    // A power of two's biased exponent field is its whole value.
    u16::try_from(((c.to_bits() >> 52) & 0x7ff).checked_sub(1023)?).ok()
}

/// GPUI's cell bracket for a `w` by `h` device-px box of `curves` curves and L1 length `l1`,
/// covering every box whose edges each lie within `near` px of it; None when an input is not
/// finite or a cell overflows f64.
pub fn bracket(curves: u64, w: f64, h: f64, l1: f64, near: f64) -> Option<Bracket> {
    if ![w, h, l1, near].iter().all(|v| v.is_finite()) {
        return None;
    }
    // GPUI sizes its grid from the margined box, whose floored left edge adds up to 1 px more.
    let (wn, hn) = (
        (w + 2.0 * MARGIN_PX - 2.0 * near).max(0.0),
        (h + 2.0 * MARGIN_PX - 2.0 * near).max(0.0),
    );
    let (wg, hg) = (
        w + 2.0 * MARGIN_PX + 2.0 * near + 1.0,
        h + 2.0 * MARGIN_PX + 2.0 * near + 1.0,
    );
    let n = curves as f64;
    let c_lo = cell_min(wn, hn);
    let c_ref = cell_min(wg, hg);
    // GPUI's pick costs no more than c_ref's cost on the grown box, U, and at least n curves
    // over its own area, which bounds that area; past the whole narrow box it bounds nothing.
    let extent = wg.max(hg);
    let u_at = |c: f64| {
        let listings = if c >= extent { n } else { n + l1 / c };
        let grid = ((wg / c).floor() + 1.0) * ((hg / c).floor() + 1.0);
        listings * (320.0 + c.min(wg) * c.min(hg) / 2.0) + grid * 95.0
    };
    // A box in reach may size its reference cell finer than c_ref, so U takes the largest
    // cost over every reference cell in reach, keeping the bracket over each box's own.
    let mut c = cell_min(wn + 1.0, hn + 1.0);
    let mut u = u_at(c);
    while c < c_ref && c.is_finite() {
        c *= 2.0;
        u = u.max(u_at(c));
    }
    let t = 2.0 * u / n.max(1.0) - 640.0;
    if t.is_nan() {
        return None;
    }
    let c_hi = if t >= wn * hn {
        let mut c = c_ref;
        while c < extent && c.is_finite() {
            c *= 2.0;
        }
        c
    } else {
        let mut c = c_lo;
        while (2.0 * c).min(wn) * (2.0 * c).min(hn) <= t && c.is_finite() {
            c *= 2.0;
        }
        c
    };
    // The widest box in reach starts its own bracket no finer than this.
    let c_floor = cell_min(
        w + 2.0 * MARGIN_PX + 2.0 * near,
        h + 2.0 * MARGIN_PX + 2.0 * near,
    );
    Some(Bracket::new(
        cell_exponent(c_lo)?,
        cell_exponent(c_hi.max(c_floor))?,
    ))
}

/// The shade charge of a set spanning `bounds` under `clip`, for any box within `near` px,
/// using `bracket`; u64::MAX when `bracket` is None or any input is not finite.
pub fn shade(
    curves: u64,
    bounds: Rect,
    l1: f64,
    clip: Rect,
    near: f64,
    bracket: Option<Bracket>,
) -> u64 {
    let all = [
        bounds.x0, bounds.y0, bounds.x1, bounds.y1, l1, near, clip.x0, clip.y0, clip.x1, clip.y1,
    ];
    let Some(bracket) = bracket.filter(|_| all.iter().all(|v| v.is_finite())) else {
        return u64::MAX;
    };
    // d: the set's box grown past the margin and pixel rounding, then clipped.
    let g = near + 1.0;
    let (x0, x1, y0, y1) = (bounds.x0 - g, bounds.x1 + g, bounds.y0 - g, bounds.y1 + g);
    let dw = (x1.min(clip.x1) - x0.max(clip.x0)).max(0.0);
    let dh = (y1.min(clip.y1) - y0.max(clip.y0)).max(0.0);
    let n = curves as f64;
    // Each visible cell evaluates its listed curves at each of its pixels, plus every pixel once;
    // the worst cell in the bracket covers GPUI's pick, and no pixel sees a curve twice.
    let worst = (bracket.lo..=bracket.hi)
        .map(|e| {
            let c = 2.0_f64.powi(i32::from(e));
            let listings = n * 3.0 + (l1 / c).ceil();
            let cells = (near_span(x0, x1, clip.x0, clip.x1, c)
                * near_span(y0, y1, clip.y0, clip.y1, c))
            .min(GRID_CELLS_MAX);
            listings.min(n * cells) * c.min(dw) * c.min(dh) + dw * dh
        })
        .fold(0.0_f64, f64::max);
    let charge = worst.min((n + 1.0) * dw * dh);
    if charge.is_finite() {
        charge as u64
    } else {
        u64::MAX
    }
}

/// GPUI's cell bracket for a cut of at most `most` and at least `fewest` curves in a `w` by `h`
/// device-px box of L1 length `l1`, and GPUI's own cost at the cheapest cell it considers; for
/// every box within [`NEAR_PX`]. None when an input is not finite.
pub fn cut_bracket(most: u64, fewest: u64, w: f64, h: f64, l1: f64) -> Option<(Bracket, f64)> {
    if ![w, h, l1].iter().all(|v| v.is_finite()) {
        return None;
    }
    // The narrowest and the widest margined box in reach, as `bracket` sizes them.
    let (wn, hn) = (
        (w + 2.0 * MARGIN_PX - 2.0 * NEAR_PX).max(0.0),
        (h + 2.0 * MARGIN_PX - 2.0 * NEAR_PX).max(0.0),
    );
    let (wg, hg) = (
        w + 2.0 * MARGIN_PX + 2.0 * NEAR_PX + 1.0,
        h + 2.0 * MARGIN_PX + 2.0 * NEAR_PX + 1.0,
    );
    let n = most as f64;
    let cost = |c: f64| {
        let grid = ((wg / c).floor() + 1.0) * ((hg / c).floor() + 1.0);
        (n + l1 / c) * (320.0 + c.min(wg) * c.min(hg) / 2.0) + grid * 95.0
    };
    // Every box in reach considers each size from the widest box's first to the narrowest one's
    // last, so the cheapest of those bounds what GPUI's pick costs.
    let c_ref = cell_min(wg, hg);
    let (mut c, mut u) = (c_ref, cost(c_ref));
    while c < wn.max(hn) {
        c *= 2.0;
        u = u.min(cost(c));
    }
    // The pick lists at least `fewest` curves over its own area and costs no more than `u`. With
    // no floor `t` is infinite and the search ends at the path's extent.
    let t = 2.0 * u / (fewest as f64) - 640.0;
    let extent = wg.max(hg);
    let c_lo = cell_min(wn, hn);
    let mut c_hi = c_lo;
    while c_hi < extent && (2.0 * c_hi).min(wn) * (2.0 * c_hi).min(hn) <= t {
        c_hi *= 2.0;
    }
    let bracket = Bracket::new(cell_exponent(c_lo)?, cell_exponent(c_hi.max(c_ref))?);
    Some((bracket, u))
}

/// The price of a cut of at most `most` and at least `fewest` curves spanning `bounds` (device
/// px, L1 length `l1`) under `clip`, for every box within [`NEAR_PX`]; [`PathCost::MAX`] when an
/// input is not finite.
pub fn cut_cost(most: u64, fewest: u64, bounds: Rect, l1: f64, clip: Rect) -> PathCost {
    let edges = [
        bounds.x0, bounds.y0, bounds.x1, bounds.y1, clip.x0, clip.y0, clip.x1, clip.y1,
    ];
    let bracket = cut_bracket(most, fewest, bounds.width(), bounds.height(), l1);
    let Some((br, u)) = bracket.filter(|_| edges.iter().all(|v| v.is_finite())) else {
        return PathCost::MAX;
    };
    let bytes = path_cost_near_in(most, bounds, l1, clip, None).bytes;
    let g = NEAR_PX + 1.0;
    let (x0, x1, y0, y1) = (bounds.x0 - g, bounds.x1 + g, bounds.y0 - g, bounds.y1 + g);
    let dw = (x1.min(clip.x1) - x0.max(clip.x0)).max(0.0);
    let dh = (y1.min(clip.y1) - y0.max(clip.y0)).max(0.0);
    let n = most as f64;
    let worst = (br.lo..=br.hi)
        .map(|e| {
            let c = 2.0_f64.powi(i32::from(e));
            let area = c.min(dw) * c.min(dh);
            let cells = (near_span(x0, x1, clip.x0, clip.x1, c)
                * near_span(y0, y1, clip.y0, clip.y1, c))
            .min(GRID_CELLS_MAX);
            // Three bounds on the curves evaluated in this cell size: all listings at a whole
            // cell each, every curve in every visible cell, and what GPUI's own cost allows.
            ((3.0 * n + (l1 / c).ceil()) * area)
                .min(n * cells * area)
                .min(2.0 * u + 2.0 * n * area)
        })
        .fold(0.0_f64, f64::max);
    // No pixel evaluates a curve twice.
    let charge = (worst + dw * dh).min((n + 1.0) * dw * dh);
    // `as` saturates, and every term is finite or +infinity here.
    PathCost::new(bytes, charge.ceil() as u64)
}

/// The cells GPUI can really pick for the cut [`cut_bracket`] describes, within that bracket.
/// None when an input is not finite.
pub fn cut_cells(most: u64, fewest: u64, w: f64, h: f64, l1: f64) -> Option<Bracket> {
    let (mut br, _) = cut_bracket(most, fewest, w, h, l1)?;
    // The narrowest and the widest margined box in reach, as `cut_bracket` sizes them.
    let (wn, hn) = (
        (w + 2.0 * MARGIN_PX - 2.0 * NEAR_PX).max(0.0),
        (h + 2.0 * MARGIN_PX - 2.0 * NEAR_PX).max(0.0),
    );
    let (wg, hg) = (
        w + 2.0 * MARGIN_PX + 2.0 * NEAR_PX + 1.0,
        h + 2.0 * MARGIN_PX + 2.0 * NEAR_PX + 1.0,
    );
    let n = fewest as f64;
    // Whether GPUI pays less for cells of `b` than of a coarser `c`, whatever the cut's real count,
    // length and box: the least `c` can cost over the most `b` can.
    let beats = |b: f64, c: f64| {
        let area_b = 320.0 + b.min(wg) * b.min(hg) / 2.0;
        let area_c = 320.0 + c.min(wn) * c.min(hn) / 2.0;
        let grid = ((wg / b).floor() + 1.0) * ((hg / b).floor() + 1.0);
        // GPUI counts no crossings for a cell that spans the whole path.
        let per_px = if c >= wn.max(hn) { 0.0 } else { area_c / c };
        let gap = n * (area_c - area_b) + ((per_px - area_b / b) * l1).min(0.0) - 95.0 * grid;
        // GPUI compares in f32, so a near tie may go either way.
        area_c > area_b && gap > 0.01 * (n * area_b + l1 * area_b / b)
    };
    // Every box in reach considers the sizes from here on, so only these can beat another, and the
    // first of them always stays.
    let first = br.lo.max(cell_exponent(cell_min(wg, hg))?);
    let cell = |e: u16| 2.0_f64.powi(i32::from(e));
    while br.hi > first && (first..br.hi).any(|b| beats(cell(b), cell(br.hi))) {
        br.hi -= 1;
    }
    Some(br)
}

/// The shade of the cut [`cut_cost`] prices, closer: every listing at a whole cell of the dearest
/// size in [`cut_cells`], plus the canvas once. Only the free slot reads it. u64::MAX when any
/// input is not finite, the clip included.
pub fn cut_slot_shade(most: u64, fewest: u64, bounds: Rect, l1: f64, clip: Rect) -> u64 {
    let edges = [
        bounds.x0, bounds.y0, bounds.x1, bounds.y1, clip.x0, clip.y0, clip.x1, clip.y1,
    ];
    let cells = cut_cells(most, fewest, bounds.width(), bounds.height(), l1);
    let Some(br) = cells.filter(|_| edges.iter().all(|v| v.is_finite())) else {
        return u64::MAX;
    };
    let worst = (br.lo..=br.hi)
        .map(|e| {
            let c = 2.0_f64.powi(i32::from(e));
            (3.0 * most as f64 + (l1 / c).ceil()) * c * c
        })
        .fold(0.0_f64, f64::max);
    let canvas = clip.width().max(0.0) * clip.height().max(0.0);
    // `as` saturates, and every term is finite or +infinity here.
    (worst + canvas).ceil() as u64
}

/// The length of line a cut draws, weighed by the cell it is drawn in: `l1` times the coarsest
/// size in [`cut_cells`], rounded up. u64::MAX when any input is not finite.
pub fn cut_line_shade(most: u64, fewest: u64, w: f64, h: f64, l1: f64) -> u64 {
    cut_cells(most, fewest, w, h, l1).map_or(u64::MAX, |br| (l1 * br.hi_cell()).ceil() as u64)
}

/// What one visible item would cost to paint.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cost {
    /// The detail its size on screen calls for.
    pub natural: Detail,
    /// Path bytes at `Full` detail.
    pub full: u64,
    /// Path bytes at `Simple` detail.
    pub simple: u64,
    /// Glyphs of its label; 0 when it paints none.
    pub glyphs: usize,
    /// Shade at `Full` detail, in curve-pixel evaluations.
    pub full_shade: u64,
    /// Shade at `Simple` detail, in curve-pixel evaluations.
    pub simple_shade: u64,
}

impl Cost {
    /// The cost of an item at `natural` detail.
    pub fn new(
        natural: Detail,
        full: u64,
        simple: u64,
        glyphs: usize,
        full_shade: u64,
        simple_shade: u64,
    ) -> Self {
        Self {
            natural,
            full,
            simple,
            glyphs,
            full_shade,
            simple_shade,
        }
    }
}

/// What one item may paint this frame.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grant {
    /// The detail to paint at.
    pub detail: Detail,
    /// Whether to paint its label.
    pub label: bool,
}

impl Grant {
    /// A grant of `detail`, with or without the label.
    pub fn new(detail: Detail, label: bool) -> Self {
        Self { detail, label }
    }
}

/// Whether `grant` paints the item as its size on screen would: its natural detail, with its
/// label unless it is a dot.
pub fn whole(cost: &Cost, grant: &Grant) -> bool {
    let label = cost.glyphs > 0 && cost.natural != Detail::Dot;
    grant.detail == cost.natural && grant.label == label
}

/// The bytes an item granted `was` gives back when it is raised: an outline's; a dot holds none.
fn held(was: Grant, cost: &Cost) -> u64 {
    if was.detail == Detail::Simple {
        cost.simple
    } else {
        0
    }
}

/// What the item the free slot paid for took of the slot's limits, over all its cut sets; `shade`
/// with its other rough sets.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SlotUse {
    line: u64,
    shade: u64,
}

impl SlotUse {
    /// The use of an item whose cuts draw `line` and charge `shade`, its slot price.
    pub const fn new(line: u64, shade: u64) -> Self {
        Self { line, shade }
    }
}

/// What is left of a frame's budget while it is handed out, topmost item first.
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct Pools {
    glyphs: usize,
    bytes: u64,
    shade: u64,
    solo_max: u64,
    /// Whether no item has been granted shade yet, so the next may take up to `solo_max`.
    solo: bool,
    /// Whether the slot beside the pool, of `solo_max`, has paid for no item yet.
    slot: bool,
    /// Whether an item was raised beside the one the slot paid for.
    shared: bool,
    /// Subpaths of the fills looked at so far.
    looked: u64,
    /// Whether no cut has been refused yet.
    cutting: bool,
}

impl Default for Pools {
    /// A whole frame's budget.
    fn default() -> Self {
        Self::new(GLYPHS_MAX, PATH_BYTES_MAX, SHADE_MAX, SHADE_SOLO_MAX)
    }
}

impl Pools {
    /// Full pools of glyphs, path bytes and shade, and a slot beside them that pays up to
    /// `solo_max` for one item: the first granted any shade, when the shade pool cannot, or else
    /// one raised by [`Pools::upgrade`], refused by the pass or skipped by it.
    pub fn new(glyphs_max: usize, path_bytes_max: u64, shade_max: u64, solo_max: u64) -> Self {
        Self {
            glyphs: glyphs_max,
            bytes: path_bytes_max,
            shade: shade_max,
            solo_max,
            solo: true,
            slot: true,
            shared: false,
            looked: 0,
            cutting: true,
        }
    }

    /// Whether `bytes` and `shade` both still fit.
    pub fn fits(&self, bytes: u64, shade: u64) -> bool {
        // Until some item is granted shade the limit is the solo cap, so one large shape keeps
        // its detail; the slot pays for what the pool cannot.
        let limit = if self.solo {
            self.shade.max(self.solo_max)
        } else {
            self.shade
        };
        bytes <= self.bytes && shade <= limit
    }

    /// Whether the fills looked at so far total less than [`FILL_SUBPATHS_MAX`].
    pub fn may_look(&self) -> bool {
        self.looked < FILL_SUBPATHS_MAX
    }

    /// Counts a fill of `subpaths` as looked at, granted or not, saturating.
    pub fn look(&mut self, subpaths: u64) {
        self.looked = self.looked.saturating_add(subpaths);
    }

    /// Whether an item cut to the canvas may be granted `bytes` and `shade`: both fit, and unless
    /// the solo limit is still free it charges at most [`SHADE_CUT_MAX`].
    pub fn fits_cut(&self, bytes: u64, shade: u64) -> bool {
        self.fits(bytes, shade) && (self.solo || shade <= SHADE_CUT_MAX)
    }

    /// Whether the pool may pay for a cut of `shade`: a first shaded item must leave it
    /// [`SHADE_CUT_MAX`], so small shapes beneath do not come and go during a pan. Later cuts have
    /// their own cap in [`Pools::fits_cut`].
    pub fn keeps_reserve(&self, shade: u64) -> bool {
        !self.solo || shade.saturating_add(SHADE_CUT_MAX) <= self.shade
    }

    /// Whether no cut has been refused yet, so the next item may be cut too.
    pub fn may_cut(&self) -> bool {
        self.cutting
    }

    /// Records a refused cut: no later item is cut from these pools.
    pub fn end_cuts(&mut self) {
        self.cutting = false;
    }

    /// Grants the next item down and takes its cost from the pools. A first shaded item that
    /// charges more than the shade pool holds is paid by the slot.
    pub fn grant(&mut self, cost: &Cost) -> Grant {
        // The item takes the richest detail that still fits, dots being free, then its whole
        // label if the glyph pool still holds it.
        let steps = match cost.natural {
            Detail::Full => [
                Some((Detail::Full, cost.full, cost.full_shade)),
                Some((Detail::Simple, cost.simple, cost.simple_shade)),
            ],
            Detail::Simple => [Some((Detail::Simple, cost.simple, cost.simple_shade)), None],
            Detail::Dot | _ => [None, None],
        };
        let (detail, bytes, shade) = steps
            .into_iter()
            .flatten()
            .find(|&(_, bytes, shade)| self.fits(bytes, shade))
            .unwrap_or((Detail::Dot, 0, 0));
        self.bytes -= bytes;
        // Only a first item fits with more than the pool holds, so the slot is still free here.
        if shade > self.shade {
            self.spend_slot(cost.simple_shade.min(shade));
        } else {
            self.shade -= shade;
        }
        self.solo &= shade == 0;
        self.grant_label(detail, cost.glyphs)
    }

    /// Grants the frame's first shaded item Full and has the slot pay its shade, though the pool
    /// could. The caller has checked `cost`'s Full charges with [`Pools::fits_cut`].
    pub fn grant_from_slot(&mut self, cost: &Cost) -> Grant {
        self.bytes -= cost.full;
        self.spend_slot(cost.simple_shade.min(cost.full_shade));
        self.solo = false;
        self.grant_label(Detail::Full, cost.glyphs)
    }

    /// Raises an item granted `was` to Full at `cost`, with the slot paying its shade. The bytes
    /// `was` holds count towards the new ones, and what it paid the shade pool stays paid. A label
    /// it has is kept; another is granted only if the glyph pool still holds it. None, with nothing
    /// changed, when the bytes do not suffice, the slot is spent or the shade is over `solo_max`.
    pub fn upgrade(&mut self, was: Grant, cost: &Cost) -> Option<Grant> {
        if !self.slot_holds(was, cost) {
            return None;
        }
        self.bytes = self.bytes.saturating_add(held(was, cost)) - cost.full;
        self.slot = false;
        Some(self.raised_label(was, cost.glyphs))
    }

    /// [`Pools::upgrade`] for a cut whose shade is its slot price, [`cut_slot_shade`]; None, with
    /// nothing changed, past [`SHADE_SLOT_CUT_MAX`] too.
    pub fn upgrade_cut(&mut self, was: Grant, cost: &Cost) -> Option<Grant> {
        if cost.full_shade > SHADE_SLOT_CUT_MAX {
            return None;
        }
        self.upgrade(was, cost)
    }

    /// Raises an item from `was` to its hatched cut beside the slot's payer. `cost.full_shade` is its
    /// slot price and `line` what its cut sets draw. None, with nothing changed, while the slot is
    /// free, after a first such raise, and past a limit.
    pub fn share_cut(
        &mut self,
        was: Grant,
        cost: &Cost,
        line: u64,
        used: SlotUse,
    ) -> Option<Grant> {
        // The two cuts together keep within what the slot allows one, and the whole frame within a
        // lower limit on bytes than the pool's, since its CPU time follows them.
        let left = self.bytes.saturating_add(held(was, cost));
        let frame = PATH_BYTES_MAX
            .saturating_sub(left)
            .saturating_add(cost.full);
        let fits = used.line.saturating_add(line) <= SHADE_SLOT_LINE_MAX
            && used.shade.saturating_add(cost.full_shade) <= SHADE_SLOT_CUT_MAX
            && frame <= SHARE_BYTES_MAX;
        if self.slot || self.shared || !fits {
            return None;
        }
        self.bytes = left.checked_sub(cost.full)?;
        self.shared = true;
        Some(self.raised_label(was, cost.glyphs))
    }

    /// Whether something took the free slot.
    pub fn slot_spent(&self) -> bool {
        !self.slot
    }

    /// Whether the slot is free and holds `cost`'s Full charges for an item granted `was`, whose
    /// bytes count towards the new ones, as in [`Pools::upgrade`]. Changes nothing.
    pub fn slot_holds(&self, was: Grant, cost: &Cost) -> bool {
        self.slot
            && cost.full_shade <= self.solo_max
            && cost.full <= self.bytes.saturating_add(held(was, cost))
    }

    /// Spends the slot on an item and charges the pool its `outline`, as if it had stepped down,
    /// or nothing when the pool holds less.
    fn spend_slot(&mut self, outline: u64) {
        debug_assert!(self.slot, "the slot pays for one item a frame");
        self.slot = false;
        self.shade = self.shade.checked_sub(outline).unwrap_or(self.shade);
    }

    /// The grant of `detail`, with its whole label of `glyphs` if it is no dot and the glyph pool
    /// still holds it.
    fn grant_label(&mut self, detail: Detail, glyphs: usize) -> Grant {
        let label = detail != Detail::Dot && glyphs > 0 && glyphs <= self.glyphs;
        if label {
            self.glyphs -= glyphs;
        }
        Grant { detail, label }
    }

    /// The Full grant of an item raised from `was`: a label it has is kept and not paid for again,
    /// another of `glyphs` is granted as [`Pools::grant_label`] does.
    fn raised_label(&mut self, was: Grant, glyphs: usize) -> Grant {
        if was.label {
            return Grant::new(Detail::Full, true);
        }
        self.grant_label(Detail::Full, glyphs)
    }

    /// Everything the pools still hold.
    #[cfg(test)]
    pub(crate) fn left(&self) -> Left {
        Left {
            glyphs: self.glyphs,
            bytes: self.bytes,
            shade: self.shade,
            solo: self.solo,
            slot: self.slot,
            shared: self.shared,
            looked: self.looked,
            cutting: self.cutting,
        }
    }
}

/// What [`Pools`] hold, for tests.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Left {
    pub(crate) glyphs: usize,
    pub(crate) bytes: u64,
    pub(crate) shade: u64,
    pub(crate) solo: bool,
    pub(crate) slot: bool,
    pub(crate) shared: bool,
    pub(crate) looked: u64,
    pub(crate) cutting: bool,
}

/// One grant per cost, in the same (paint) order, handed out topmost first.
pub fn allocate(costs: &[Cost]) -> Vec<Grant> {
    allocate_solo(costs, GLYPHS_MAX, PATH_BYTES_MAX, SHADE_MAX, SHADE_SOLO_MAX)
}

/// One grant per cost, topmost first, from the given glyph, byte and shade pools.
pub fn allocate_within(
    costs: &[Cost],
    glyphs_max: usize,
    path_bytes_max: u64,
    shade_max: u64,
) -> Vec<Grant> {
    allocate_solo(costs, glyphs_max, path_bytes_max, shade_max, shade_max)
}

/// One grant per cost, topmost first, from the given pools, where a slot of `solo_max` pays for
/// the first item granted any shade when the shade pool cannot. Total granted shade never exceeds
/// `shade_max + solo_max`.
pub fn allocate_solo(
    costs: &[Cost],
    glyphs_max: usize,
    path_bytes_max: u64,
    shade_max: u64,
    solo_max: u64,
) -> Vec<Grant> {
    let mut pools = Pools::new(glyphs_max, path_bytes_max, shade_max, solo_max);
    let mut grants: Vec<Grant> = costs.iter().rev().map(|c| pools.grant(c)).collect();
    grants.reverse();
    grants
}

#[cfg(test)]
pub(crate) mod tests {
    use std::mem::size_of;

    use gpui_kit::{MonochromeSprite, PathCurve, PathPaint, PathTile, Quad, Underline};
    use placemat_core::scene::ROUND_CAP_MIN_PX;
    use proptest::prelude::{
        Just, ProptestConfig, Strategy, prop_assert, prop_assume, prop_oneof, proptest,
    };
    use proptest::test_runner::TestCaseError;

    use super::*;

    #[test]
    fn gpui_instances_have_the_sizes_the_costs_assume() {
        assert_eq!(size_of::<MonochromeSprite>(), 112, "glyph sprite");
        assert_eq!(size_of::<PathCurve>(), 40, "path curve");
        assert_eq!(size_of::<PathTile>(), 56, "path tile");
        assert_eq!(size_of::<PathPaint>(), 112, "path paint");
        assert_eq!(size_of::<Quad>(), 160, "quad");
        assert_eq!(size_of::<Underline>(), 64, "underline");
    }

    #[test]
    fn labels_go_to_the_topmost_items_whole() {
        let costs = [Cost::new(Detail::Full, 0, 0, 100, 0, 0); 3];
        let labels: Vec<bool> = allocate_within(&costs, 250, u64::MAX, u64::MAX)
            .iter()
            .map(|g| g.label)
            .collect();
        assert_eq!(
            labels,
            [false, true, true],
            "topmost wins, never a split label"
        );
    }

    #[test]
    fn detail_steps_down_from_the_top_as_the_path_pool_runs_out() {
        let c = Cost::new(Detail::Full, 1000, 100, 0, 0, 0);
        let details: Vec<Detail> = allocate_within(&[c; 3], 0, c.full + c.simple, u64::MAX)
            .iter()
            .map(|g| g.detail)
            .collect();
        assert_eq!(
            details,
            [Detail::Dot, Detail::Simple, Detail::Full],
            "{c:?}"
        );
    }

    #[test]
    fn a_full_cost_equal_to_the_bytes_left_is_granted_full() {
        let exact = Cost::new(Detail::Full, 1000, 100, 0, 0, 0);
        let granted = allocate_within(&[exact], 0, 1000, u64::MAX)[0].detail;
        assert_eq!(granted, Detail::Full, "an exact fit is a fit");
        let over = Cost::new(Detail::Full, 1001, 100, 0, 0, 0);
        let granted = allocate_within(&[over], 0, 1000, u64::MAX)[0].detail;
        assert_eq!(granted, Detail::Simple, "one byte over steps down");
    }

    #[test]
    fn shade_alone_steps_full_down_to_simple_and_to_a_dot() {
        let c = Cost::new(Detail::Full, 0, 0, 0, 1000, 100);
        let details: Vec<Detail> = allocate_within(&[c; 3], 0, u64::MAX, 1100)
            .iter()
            .map(|g| g.detail)
            .collect();
        assert_eq!(
            details,
            [Detail::Dot, Detail::Simple, Detail::Full],
            "{c:?}"
        );
    }

    #[test]
    fn each_pool_is_debited_by_the_step_taken() {
        let c = Cost::new(Detail::Full, 5, 1, 0, 5, 1);
        let details = |bytes, shade| -> Vec<Detail> {
            allocate_within(&[c; 3], 0, bytes, shade)
                .iter()
                .map(|g| g.detail)
                .collect()
        };
        assert_eq!(
            details(10, u64::MAX),
            [Detail::Dot, Detail::Full, Detail::Full],
            "bytes debited"
        );
        assert_eq!(
            details(u64::MAX, 10),
            [Detail::Dot, Detail::Full, Detail::Full],
            "shade debited"
        );
        // Bytes fit Full for the bottom item but shade only fits Simple.
        assert_eq!(
            details(15, 11),
            [Detail::Simple, Detail::Full, Detail::Full],
            "both checked"
        );
    }

    #[test]
    fn a_dot_is_free_in_both_pools() {
        let costs = [
            Cost::new(Detail::Full, 10, 1, 0, 10, 1),
            Cost::new(Detail::Dot, u64::MAX, u64::MAX, 0, u64::MAX, u64::MAX),
        ];
        let details: Vec<Detail> = allocate_within(&costs, 0, 10, 10)
            .iter()
            .map(|g| g.detail)
            .collect();
        assert_eq!(
            details,
            [Detail::Full, Detail::Dot],
            "the dot above takes nothing"
        );
    }

    #[test]
    fn a_maximal_shade_paints_a_dot() {
        let c = Cost::new(Detail::Full, 0, 0, 0, u64::MAX, u64::MAX);
        assert_eq!(
            allocate(&[c])[0].detail,
            Detail::Dot,
            "a non-finite shade never fits"
        );
    }

    proptest! {
        #[test]
        fn granted_bytes_and_shade_never_exceed_their_pools(
            items in proptest::collection::vec(
                (0_u64..2000, 0_u64..2000, 0_u64..2000, 0_u64..2000, 0_usize..3), 0..40),
            bytes_max in 0_u64..20_000, shade_max in 0_u64..20_000,
        ) {
            let natural = [Detail::Full, Detail::Simple, Detail::Dot];
            let costs: Vec<Cost> = items
                .iter()
                .map(|&(f, s, fs, ss, d)| Cost::new(natural[d], f, s, 0, fs, ss))
                .collect();
            let (mut bytes, mut shade) = (0_u64, 0_u64);
            for (c, g) in costs.iter().zip(allocate_within(&costs, 0, bytes_max, shade_max)) {
                let (b, s) = match g.detail {
                    Detail::Full => (c.full, c.full_shade),
                    Detail::Simple => (c.simple, c.simple_shade),
                    Detail::Dot | _ => (0, 0),
                };
                bytes += b;
                shade += s;
            }
            prop_assert!(bytes <= bytes_max, "{bytes} bytes granted of {bytes_max}");
            prop_assert!(shade <= shade_max, "{shade} shade granted of {shade_max}");
        }

        #[test]
        fn granted_shade_never_exceeds_the_pool_or_the_solo_cap(
            items in proptest::collection::vec(
                (0_u64..2000, 0_u64..2000, 0_u64..4000, 0_u64..4000, 0_usize..3), 0..40),
            bytes_max in 0_u64..20_000, shade_max in 0_u64..4000, solo_max in 0_u64..8000,
        ) {
            let natural = [Detail::Full, Detail::Simple, Detail::Dot];
            let costs: Vec<Cost> = items
                .iter()
                .map(|&(f, s, fs, ss, d)| Cost::new(natural[d], f, s, 0, fs, ss))
                .collect();
            let grants = allocate_solo(&costs, 0, bytes_max, shade_max, solo_max);
            let (mut total, mut largest) = (0_u64, 0_u64);
            // Topmost first, as the pools are handed out.
            for (c, g) in costs.iter().zip(grants).rev() {
                let s = match g.detail {
                    Detail::Full => c.full_shade,
                    Detail::Simple => c.simple_shade,
                    Detail::Dot | _ => 0,
                };
                if s > shade_max {
                    prop_assert!(total == 0 && largest == 0, "only the first goes past the pool");
                    prop_assert!(s <= solo_max, "{s} shade granted of a slot of {solo_max}");
                    largest = s;
                } else {
                    total += s;
                }
            }
            prop_assert!(total <= shade_max, "{total} shade granted of {shade_max}");
        }
    }

    #[test]
    fn the_first_shaded_item_may_take_the_solo_cap_and_leaves_the_pool_less_its_outline() {
        // Paint order: the topmost item is last.
        let below = Cost::new(Detail::Full, 0, 0, 0, 10, 10);
        let top = Cost::new(Detail::Full, 0, 0, 0, 500, 50);
        let details = |below: [Cost; 1]| -> Vec<Detail> {
            allocate_solo(&[below[0], top], 0, u64::MAX, 100, 1000)
                .iter()
                .map(|g| g.detail)
                .collect()
        };
        assert_eq!(details([below]), [Detail::Full, Detail::Full]);
        let over = Cost::new(Detail::Full, 0, 0, 0, 51, 51);
        assert_eq!(details([over]), [Detail::Dot, Detail::Full], "50 are left");
    }

    #[test]
    fn a_first_item_over_the_solo_cap_steps_down() {
        let details = |c: Cost| allocate_solo(&[c], 0, u64::MAX, 100, 1000)[0].detail;
        let simple_fits = Cost::new(Detail::Full, 0, 0, 0, 2000, 800);
        assert_eq!(details(simple_fits), Detail::Simple, "{simple_fits:?}");
        let nothing_fits = Cost::new(Detail::Full, 0, 0, 0, 2000, 1500);
        assert_eq!(details(nothing_fits), Detail::Dot, "{nothing_fits:?}");
    }

    #[test]
    fn the_solo_slot_is_spent_by_the_first_shaded_grant_even_inside_the_pool() {
        let below = Cost::new(Detail::Full, 0, 0, 0, 500, 20);
        let top = Cost::new(Detail::Full, 0, 0, 0, 50, 5);
        let details: Vec<Detail> = allocate_solo(&[below, top], 0, u64::MAX, 100, 1000)
            .iter()
            .map(|g| g.detail)
            .collect();
        assert_eq!(
            details,
            [Detail::Simple, Detail::Full],
            "the slot went to the top"
        );
    }

    #[test]
    fn items_needing_no_shade_leave_the_solo_slot_free() {
        let below = Cost::new(Detail::Full, 0, 0, 0, 500, 50);
        let free = Cost::new(Detail::Full, 10, 1, 0, 0, 0);
        let dot = Cost::new(Detail::Dot, 0, 0, 0, 900, 900);
        let details: Vec<Detail> = allocate_solo(&[below, free, dot], 0, u64::MAX, 100, 1000)
            .iter()
            .map(|g| g.detail)
            .collect();
        assert_eq!(
            details,
            [Detail::Full, Detail::Full, Detail::Dot],
            "the shaded item below still takes the slot"
        );
    }

    #[test]
    fn a_label_too_big_for_the_pool_leaves_it_to_the_next() {
        let costs = [
            Cost::new(Detail::Full, 0, 0, 10, 0, 0),
            Cost::new(Detail::Full, 0, 0, GLYPHS_MAX + 1, 0, 0),
        ];
        let labels: Vec<bool> = allocate(&costs).iter().map(|g| g.label).collect();
        assert_eq!(
            labels,
            [true, false],
            "the oversized label alone is dropped"
        );
    }

    #[test]
    fn a_dot_never_gets_a_label() {
        let costs = [Cost::new(Detail::Dot, 0, 0, 10, 0, 0)];
        assert!(!allocate(&costs)[0].label, "a dot has no room for text");
    }

    #[test]
    fn label_cost_counts_non_whitespace_chars_and_one_quad_per_tag() {
        assert_eq!(label_cost(&laid_out("a b\n \tcé ")), 4);
        let tagged = laid_out("a\u{202E}");
        assert_eq!(
            label_cost(&tagged),
            1 + 8 + QUAD_GLYPHS,
            "{:?}",
            tagged.lines
        );
    }

    #[test]
    fn label_cost_adds_one_slot_per_marked_char() {
        let mixed = laid_out("p\u{430}ypal.com login");
        assert_eq!(mixed.marks(), 6);
        assert_eq!(label_cost(&mixed), 15 + 6 * MARK_GLYPHS);
        assert_eq!(label_cost(&laid_out("paypal.com login")), 15);
    }

    #[test]
    fn label_cost_counts_the_one_space_that_paints() {
        // Latin beside Ogham is a lookalike word, so each of its four chars is marked too.
        let ogham = laid_out("a\u{1680}\u{1680}b");
        assert_eq!((ogham.glyphs(), ogham.marks()), (4, 4));
        assert_eq!(label_cost(&ogham), 8);
        assert_eq!(label_cost(&laid_out("a\u{A0}\u{3000}b")), 2);
    }

    #[test]
    fn a_mark_span_fits_in_the_glyph_slot_it_is_charged() {
        assert!(
            MARK_GLYPHS * size_of::<MonochromeSprite>() >= size_of::<Underline>(),
            "an underline is charged at least its bytes"
        );
    }

    /// `text` laid out as a free text's label by a real scene build.
    fn laid_out(text: &str) -> Label {
        use placemat_core::board::{Board, Element, ElementId, Kind, Point, Seed, Text, ZKey};
        use placemat_core::scene::{FixedAdvance, Scene};
        let mut board = Board::new();
        let kind = Kind::Text(Text::new(Point::new(0, 0), text.to_owned()));
        let id = ElementId::new("t").unwrap();
        let seed = Seed::new(1).unwrap();
        board
            .insert(Element::new(id, seed, ZKey::new("a1").unwrap(), kind))
            .unwrap();
        let scene = Scene::build(&board, &FixedAdvance::new(0.5, 1.25));
        let all = Rect::new(-1e9, -1e9, 1e9, 1e9);
        let v = scene.visible(all).next().unwrap();
        v.geometry.label.clone().unwrap()
    }

    #[test]
    fn a_tag_quad_fits_in_the_glyph_slots_it_is_charged() {
        assert!(
            QUAD_GLYPHS * size_of::<MonochromeSprite>() >= size_of::<Quad>(),
            "a quad is charged at least its bytes"
        );
    }

    #[test]
    fn a_short_cubic_is_one_quadratic_split_three_ways() {
        assert_eq!(cubic_curves(0.0), 3, "a point still yields one quadratic");
        assert_eq!(
            cubic_curves(2.0),
            6,
            "under the tolerance: ceil of a fraction is 1"
        );
    }

    #[test]
    fn a_long_cubic_grows_by_the_cube_root() {
        // Twice 20.8 over sqrt(432) / 4 is just over 8, so its cube root rounds up to 3.
        assert_eq!(cubic_curves(8.0 * 2.6), 12, "cube root of the length");
        assert_eq!(cubic_curves(f32::INFINITY), u64::MAX, "saturates");
    }

    #[test]
    fn a_solid_stroke_costs_five_curves_a_segment_and_three_a_subpath() {
        assert_eq!(stroke_curves(4, 1, 0.0, 1.0), 5 * 4 + 3, "one open subpath");
        assert_eq!(stroke_curves(4, 2, 0.0, 1.0), 5 * 4 + 3 * 2, "two subpaths");
    }

    #[test]
    fn a_stroke_outline_crosses_both_sides_and_its_width_at_every_join_and_cap() {
        assert_eq!(
            stroke_l1(100.0, 10.0, 2, 1, 0.0, false),
            200.0 + 10.0 * (6.0 + 3.0),
            "solid"
        );
        // 1.5 periods start 2 dashes plus 1 partial: 3 more joins and 3 more subpaths.
        assert_eq!(
            stroke_l1(100.0, 10.0, 2, 1, 1.5, false),
            200.0 + 10.0 * (15.0 + 12.0),
            "dashed"
        );
    }

    #[test]
    fn every_dash_is_a_subpath_that_may_split_a_segment() {
        // 2.5 periods may start 3 dashes, plus one partial dash per subpath.
        assert_eq!(
            stroke_curves(1, 1, 2.5, 1.0),
            5 * (1 + 4) + 3 * (1 + 4),
            "dashed"
        );
        assert_eq!(stroke_curves(1, 1, f32::NAN, 1.0), u64::MAX, "fails closed");
    }

    #[test]
    fn a_round_cap_cuts_its_two_conics_as_tiny_skia_does() {
        // p is 1 up to about 33 px, then rises by one at each quartering of the error, capped at 4.
        for (width, p) in [
            (3.0, 1),
            (32.9, 1),
            (33.0, 2),
            (131.0, 2),
            (132.0, 3),
            (525.0, 3),
            (528.0, 4),
            (6000.0, 4),
        ] {
            assert_eq!(round_cap_curves(width), 2 * ((1 << p) + 2), "width {width}");
        }
        assert_eq!(round_cap_curves(f32::NAN), u64::MAX, "NaN fails closed");
        assert_eq!(
            round_cap_curves(f32::INFINITY),
            u64::MAX,
            "infinity fails closed"
        );
    }

    #[test]
    fn round_caps_replace_each_ends_butt_lines() {
        let cap = round_cap_curves(40.0);
        assert_eq!(cap, 12, "40 px quarters twice");
        assert_eq!(
            stroke_curves(2, 1, 0.0, 40.0),
            5 * 2 + (2 * cap + 1),
            "solid"
        );
        assert_eq!(
            stroke_curves(1, 1, 2.5, 40.0),
            5 * (1 + 4) + (2 * cap + 1) * (1 + 4),
            "dashed: every dash ends in two round caps"
        );
        assert_eq!(
            stroke_curves(2, 1, 0.0, ROUND_CAP_MIN_PX - 0.1),
            5 * 2 + 3,
            "under the threshold stays butt"
        );
        assert_eq!(
            stroke_curves(1, 1, 0.0, f32::NAN),
            5 + 3,
            "a NaN width strokes butt"
        );
    }

    #[test]
    fn a_round_cap_crosses_up_to_two_widths_of_grid() {
        assert_eq!(
            stroke_l1(100.0, 10.0, 2, 1, 0.0, true),
            200.0 + 10.0 * (6.0 + 4.0),
            "solid"
        );
        assert_eq!(
            stroke_l1(100.0, 10.0, 2, 1, 1.5, true),
            200.0 + 10.0 * (15.0 + 16.0),
            "dashed"
        );
    }

    #[test]
    fn cell_min_doubles_until_the_grid_has_at_most_4096_cells() {
        assert_eq!(
            cell_min(100.0, 100.0),
            16.0,
            "a small path keeps 16 px cells"
        );
        assert_eq!(
            cell_min(4096.0, 4096.0),
            128.0,
            "64 px cells make 65 x 65 > 4096"
        );
        assert_eq!(cell_min(1e6, 0.0), 256.0, "one row of 3907 cells");
    }

    #[test]
    fn path_cost_counts_listings_unclipped_and_tiles_inside_the_clip() {
        let clip = Rect::new(0.0, 0.0, 160.0, 160.0);
        let inside = Rect::new(0.0, 0.0, 160.0, 160.0);
        // 16 px cells over 160 px: 11 x 11 cells, all visible; L1 of 320 crosses 20 lines.
        assert_eq!(
            path_cost(4, inside, 320.0, clip).bytes,
            112 + 40 * (12 + 20) + 56 * 121,
            "inside"
        );
        let off = Rect::new(1000.0, 0.0, 1160.0, 160.0);
        assert_eq!(
            path_cost(4, off, 320.0, clip).bytes,
            112 + 40 * (12 + 20),
            "no visible tile"
        );
    }

    #[test]
    fn tiles_never_exceed_the_grid_cap() {
        let huge = Rect::new(-1e7, -1e7, 1e7, 1e7);
        let clip = Rect::new(0.0, 0.0, 2560.0, 1600.0);
        let cost = path_cost(0, huge, 0.0, clip).bytes;
        assert!(cost <= 112 + 56 * 4096, "{cost}");
    }

    #[test]
    fn a_non_finite_path_prices_at_the_maximum() {
        let clip = Rect::new(0.0, 0.0, 10.0, 10.0);
        let endless = Rect::new(f64::NEG_INFINITY, 0.0, 1.0, 1.0);
        assert_eq!(
            path_cost(1, endless, 1.0, clip),
            PathCost::MAX,
            "infinite bounds"
        );
        let unit = Rect::new(0.0, 0.0, 1.0, 1.0);
        assert_eq!(
            path_cost(1, unit, f64::NAN, clip),
            PathCost::MAX,
            "NaN length"
        );
        assert_eq!(
            path_cost(1, unit, f64::INFINITY, clip),
            PathCost::MAX,
            "infinite length"
        );
    }

    #[test]
    fn a_dot_with_a_label_is_whole_without_it() {
        let cost = Cost::new(Detail::Dot, 0, 0, 10, 0, 0);
        assert!(
            whole(&cost, &Grant::new(Detail::Dot, false)),
            "a dot never paints a label"
        );
    }

    #[test]
    fn a_near_price_covers_a_grid_shifted_by_a_pixel() {
        // Clipped to 15.5..16.5 px, a box from 0 lists cells 0 and 1 per axis; one from -1 only 1.
        let clip = Rect::new(15.5, 15.5, 16.5, 16.5);
        let at0 = Rect::new(0.0, 0.0, 100.0, 100.0);
        let shifted = Rect::new(-1.0, -1.0, 99.0, 99.0);
        assert!(
            path_cost(0, at0, 0.0, clip).bytes > path_cost(0, shifted, 0.0, clip).bytes,
            "the shift loses tiles"
        );
        assert!(path_cost_near(0, shifted, 0.0, clip).bytes >= path_cost(0, at0, 0.0, clip).bytes);
    }

    #[test]
    fn a_near_price_covers_the_finer_cell_of_a_narrower_box() {
        // 1023.5 px keeps 16 px cells (64 x 64 fits 4096); 1024.5 px needs 32 px cells.
        let clip = Rect::new(0.0, 0.0, 2560.0, 1600.0);
        let wide = Rect::new(0.0, 0.0, 1024.5, 1024.5);
        let narrow = Rect::new(0.5, 0.5, 1024.0, 1024.0);
        assert_eq!(cell_min(wide.width(), wide.height()), 32.0);
        assert_eq!(cell_min(narrow.width(), narrow.height()), 16.0);
        assert!(
            path_cost_near(0, wide, 1.0e5, clip).bytes >= path_cost(0, narrow, 1.0e5, clip).bytes
        );
    }

    #[test]
    fn a_non_finite_near_price_is_the_maximum() {
        let clip = Rect::new(0.0, 0.0, 10.0, 10.0);
        let endless = Rect::new(f64::NEG_INFINITY, 0.0, 1.0, 1.0);
        assert_eq!(path_cost_near(1, endless, 1.0, clip), PathCost::MAX);
        let unit = Rect::new(0.0, 0.0, 1.0, 1.0);
        assert_eq!(path_cost_near(1, unit, f64::NAN, clip), PathCost::MAX);
    }

    #[test]
    fn a_near_price_covers_a_box_grown_by_the_full_reach() {
        // Just under one cell less the reach on each side: only the full reach spans two cells.
        let clip = Rect::new(0.0, 0.0, 2560.0, 1600.0);
        let side = 16.0 - 2.0 * NEAR_PX + 0.5;
        let near = Rect::new(100.0, 100.0, 100.0 + side, 100.0 + side);
        let n = NEAR_PX;
        let fresh = Rect::new(near.x0 - n, near.y0 - n, near.x1 + n, near.y1 + n);
        assert!(path_cost_near(0, near, 0.0, clip).bytes >= path_cost(0, fresh, 0.0, clip).bytes);
    }

    #[test]
    fn a_near_shade_covers_a_tall_box_whose_grid_cell_shrinks_in_reach() {
        // The grown box needs 32 px cells to fit the grid where this narrower one keeps 16 px,
        // and the finer cell's cost bound lets its pick reach a coarser cell.
        let clip = Rect::new(0.0, 0.0, 2560.0, 1600.0);
        let near = Rect::new(0.0, 0.0, 60.47301722230071, 14989.447089433792);
        let fresh = Rect::new(1.0, -1.0, 59.47301722230071, 14988.447089433792);
        let (n, f) = (
            path_cost_near(10, near, 0.0, clip),
            path_cost(10, fresh, 0.0, clip),
        );
        assert!(
            n.shade >= f.shade,
            "near shade {} < fresh {}",
            n.shade,
            f.shade
        );
    }

    /// A shift within reach, its endpoints drawn as often as the interior.
    fn reach() -> impl Strategy<Value = f64> {
        prop_oneof![Just(-NEAR_PX), Just(NEAR_PX), -NEAR_PX..=NEAR_PX]
    }

    /// A side length, small boxes (where a pixel moves a cell) as often as large ones.
    fn side() -> impl Strategy<Value = f64> {
        prop_oneof![0.0_f64..64.0, 0.0_f64..2.0e4]
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(2048))]
        #[test]
        fn a_near_price_never_undercuts_a_box_within_reach(
            dx in -2.0e3_f64..2.6e3, dy in -2.0e3_f64..1.6e3,
            w in side(), h in side(),
            n0 in reach(), n1 in reach(), n2 in reach(), n3 in reach(),
            curves in 0_u64..10_000, l1 in 0.0_f64..1.0e6,
            cx in -2.0e3_f64..2.0e3, cy in -2.0e3_f64..2.0e3,
        ) {
            // Boxes start around the clip, so most of them reach into it.
            let (x0, y0) = (cx + dx, cy + dy);
            let near = Rect::new(x0, y0, x0 + w, y0 + h);
            let fresh = Rect::new(x0 + n0, y0 + n1, x0 + w + n2, y0 + h + n3);
            prop_assume!(fresh.x0 <= fresh.x1 && fresh.y0 <= fresh.y1);
            let clip = Rect::new(cx, cy, cx + 2560.0, cy + 1600.0);
            let (n, f) = (
                path_cost_near(curves, near, l1, clip),
                path_cost(curves, fresh, l1, clip),
            );
            prop_assert!(n.bytes >= f.bytes, "near {} < fresh {} for {near:?} vs {fresh:?} in {clip:?}", n.bytes, f.bytes);
            prop_assert!(n.shade >= f.shade, "near shade {} < fresh {} for {near:?} vs {fresh:?} in {clip:?}", n.shade, f.shade);
        }
    }

    /// The sides of the grid box gpui 0.3.0 gives a path whose curves span `x0..x1` by `y0..y1`
    /// device px: `Grid::covering`'s sizing, floor included, in f32 as GPUI runs it.
    fn gpui_box(x0: f64, y0: f64, x1: f64, y1: f64) -> (f32, f32) {
        const MARGIN: f32 = 0.5 + 1.0 / 256.0;
        let left = (x0 as f32 - MARGIN).floor();
        let top = (y0 as f32 - MARGIN).floor();
        (x1 as f32 + MARGIN - left, y1 as f32 + MARGIN - top)
    }

    /// gpui 0.3.0's cell pick for that path: `cell_size` over the box above, in f32 too.
    pub(crate) fn gpui_pick(curves: u64, l1: f64, x0: f64, y0: f64, x1: f64, y1: f64) -> f64 {
        let (sx, sy) = gpui_box(x0, y0, x1, y1);
        let (curves, length) = (curves as f32, l1 as f32);
        let grid_cells = |c: f32| ((sx / c).floor() + 1.0) * ((sy / c).floor() + 1.0);
        let extent = sx.max(sy);
        let mut c: f32 = 16.0;
        while grid_cells(c) > 4096.0 {
            c *= 2.0;
        }
        let mut best = (f32::INFINITY, c);
        loop {
            let listings = if c >= extent {
                curves
            } else {
                curves + length / c
            };
            let area = c.min(sx) * c.min(sy) / 2.0;
            let empty = (grid_cells(c) - listings).max(0.0);
            let cost = listings * (320.0 + area) + empty * 95.0;
            if cost < best.0 {
                best = (cost, c);
            }
            if c >= extent {
                return f64::from(best.1);
            }
            c *= 2.0;
        }
    }

    /// GPUI's own cost of a path of `curves` curves, L1 length `l1`, at cell size `c` in a `w`
    /// by `h` grid box, as `cell_size` counts it.
    fn gpui_cost(curves: f64, l1: f64, (w, h): (f64, f64), c: f64) -> f64 {
        let listings = if c >= w.max(h) {
            curves
        } else {
            curves + l1 / c
        };
        let grid = ((w / c).floor() + 1.0) * ((h / c).floor() + 1.0);
        listings * (320.0 + c.min(w) * c.min(h) / 2.0) + (grid - listings).max(0.0) * 95.0
    }

    /// Checks GPUI's pick for the box at `(x0, y0)` sized `w` by `h`, each edge moved by its
    /// entry of `moves` (left, top, right, bottom), lies in the box's near bracket. An
    /// inverted box is skipped.
    fn pick_in_bracket(
        curves: u64,
        l1: f64,
        (x0, y0, w, h): (f64, f64, f64, f64),
        moves: [f64; 4],
    ) -> Result<(), TestCaseError> {
        let [l, t, r, b] = moves;
        let (fx0, fy0, fx1, fy1) = (x0 + l, y0 + t, x0 + w + r, y0 + h + b);
        if fx0 > fx1 || fy0 > fy1 {
            return Ok(());
        }
        let Some(br) = bracket(curves, w, h, l1, NEAR_PX) else {
            return Err(TestCaseError::fail(format!(
                "no bracket: {curves} curves, {w} x {h}"
            )));
        };
        let pick = gpui_pick(curves, l1, fx0, fy0, fx1, fy1);
        prop_assert!(
            br.lo_cell() <= pick && pick <= br.hi_cell(),
            "pick {pick} outside {}..{} for {curves} curves, l1 {l1}, {w} x {h} at ({x0}, {y0}) moved {moves:?}",
            br.lo_cell(),
            br.hi_cell()
        );
        Ok(())
    }

    #[test]
    fn a_box_its_margined_grid_and_a_thin_box_pick_inside_their_bracket_at_every_origin() {
        // A 144 x 28 box, the box whose margined grid is 144 x 28, and a thin 28.53 x 6.71 box.
        let cases = [
            (4, 179.0, 144.0, 28.0),
            (4, 179.0, 144.0 - 2.0 * MARGIN_PX, 28.0 - 2.0 * MARGIN_PX),
            (2, 52.4, 28.53, 6.71),
        ];
        let moves = [-NEAR_PX, -0.5, 0.0, 0.5, NEAR_PX];
        for (curves, l1, w, h) in cases {
            for i in 0..16 {
                for j in 0..16 {
                    let origin = (100.0 + f64::from(i) / 16.0, 50.0 + f64::from(j) / 16.0);
                    for m in 0..625_u32 {
                        let at = |k: u32| moves[(m / 5_u32.pow(k) % 5) as usize];
                        let edges = [at(0), at(1), at(2), at(3)];
                        pick_in_bracket(curves, l1, (origin.0, origin.1, w, h), edges).unwrap();
                    }
                }
            }
        }
    }

    /// A box side: thin, small, screen-sized and far past the screen, each as often.
    fn extent() -> impl Strategy<Value = f64> {
        prop_oneof![0.0_f64..2.0, 0.0_f64..64.0, 0.0_f64..3000.0, 0.0_f64..3.0e4]
    }

    /// Checks GPUI's pick for a path of `real` curves, of which the budget knows only that they lie
    /// between `fewest` and `most`: it lies in the cut bracket and costs no more than its bound.
    /// The box and `moves` are as for `pick_in_bracket`.
    fn pick_in_cut_bracket(
        (fewest, real, most): (u64, u64, u64),
        l1: f64,
        (x0, y0, w, h): (f64, f64, f64, f64),
        [l, t, r, b]: [f64; 4],
    ) -> Result<(), TestCaseError> {
        let (fx0, fy0, fx1, fy1) = (x0 + l, y0 + t, x0 + w + r, y0 + h + b);
        prop_assume!(fx0 <= fx1 && fy0 <= fy1);
        let (br, u) = cut_bracket(most, fewest, w, h, l1).unwrap();
        let pick = gpui_pick(real, l1, fx0, fy0, fx1, fy1);
        prop_assert!(
            br.lo_cell() <= pick && pick <= br.hi_cell(),
            "pick {pick} outside {br:?} for {fewest}..{most}, really {real}, l1 {l1}, {w} x {h}"
        );
        let (sx, sy) = gpui_box(fx0, fy0, fx1, fy1);
        let cost = gpui_cost(real as f64, l1, (f64::from(sx), f64::from(sy)), pick);
        // The pick is made in f32, so it may cost a rounding error more than the best.
        prop_assert!(cost <= u * (1.0 + 1e-4), "cost {cost} over {u} at {pick}");
        Ok(())
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(4096))]
        #[test]
        fn gpui_picks_inside_the_bracket_for_every_box_within_reach(
            curves in prop_oneof![1_u64..=16, 1_u64..=5000],
            w in extent(), h in extent(),
            fill in 0.0_f64..=1.0,
            x0 in -4096.0_f64..4096.0, y0 in -4096.0_f64..4096.0,
            n0 in reach(), n1 in reach(), n2 in reach(), n3 in reach(),
        ) {
            // A monotone curve inside the box crosses at most its half-perimeter in L1.
            let l1 = fill * curves as f64 * (w + h);
            pick_in_bracket(curves, l1, (x0, y0, w, h), [n0, n1, n2, n3])?;
            let exact = bracket(curves, w, h, l1, 0.0).unwrap();
            let pick = gpui_pick(curves, l1, x0, y0, x0 + w, y0 + h);
            prop_assert!(
                exact.lo_cell() <= pick && pick <= exact.hi_cell(),
                "exact box: pick {pick} outside {exact:?}"
            );
        }

        #[test]
        fn a_cut_bracket_holds_gpuis_pick_and_its_cost_for_any_real_count(
            most in 1_u64..20_000, share in 0.0_f64..=1.0, real in 0.0_f64..=1.0,
            w in extent(), h in extent(), fill in 0.0_f64..=1.0,
            x0 in -4096.0_f64..4096.0, y0 in -4096.0_f64..4096.0,
            n0 in reach(), n1 in reach(), n2 in reach(), n3 in reach(),
        ) {
            // The curves really there lie anywhere from the floor to the bound.
            let fewest = (share * most as f64) as u64;
            let curves = (fewest + (real * (most - fewest) as f64) as u64).max(1);
            let l1 = fill * curves as f64 * (w + h);
            pick_in_cut_bracket((fewest, curves, most), l1, (x0, y0, w, h), [n0, n1, n2, n3])?;
        }
    }

    /// Checks GPUI's pick for a path of `real` curves and length `real_l1`, of which the budget
    /// knows only `fewest..=most` and the bound `l1`: it is among the cells a cut is priced at for
    /// the slot. The box and `moves` are as for `pick_in_bracket`.
    fn pick_in_cut_cells(
        (fewest, real, most): (u64, u64, u64),
        (real_l1, l1): (f64, f64),
        (x0, y0, w, h): (f64, f64, f64, f64),
        [l, t, r, b]: [f64; 4],
    ) -> Result<(), TestCaseError> {
        let (fx0, fy0, fx1, fy1) = (x0 + l, y0 + t, x0 + w + r, y0 + h + b);
        // An inverted box is skipped.
        if fx0 > fx1 || fy0 > fy1 {
            return Ok(());
        }
        let (loose, _) = cut_bracket(most, fewest, w, h, l1).unwrap();
        let cells = cut_cells(most, fewest, w, h, l1).unwrap();
        prop_assert!(
            cells.lo == loose.lo && cells.hi <= loose.hi,
            "{cells:?} in {loose:?}"
        );
        let pick = gpui_pick(real, real_l1, fx0, fy0, fx1, fy1);
        prop_assert!(
            cells.lo_cell() <= pick && pick <= cells.hi_cell(),
            "pick {pick} outside {cells:?} for {fewest}..{most}, really {real}, l1 {real_l1} of \
             {l1}, {w} x {h}"
        );
        Ok(())
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(16_384))]
        #[test]
        fn the_slots_cells_hold_gpuis_pick_for_any_real_count_and_length(
            most in prop_oneof![1_u64..200, 1_u64..20_000, 1_u64..400_000],
            share in 0.0_f64..=1.0, real in 0.0_f64..=1.0, length in 0.0_f64..=1.0,
            w in extent(), h in extent(),
            fill in prop_oneof![0.0_f64..=0.01, 0.0_f64..=1.0],
            x0 in -4096.0_f64..4096.0, y0 in -4096.0_f64..4096.0,
            n0 in reach(), n1 in reach(), n2 in reach(), n3 in reach(),
        ) {
            let fewest = (share * most as f64) as u64;
            let curves = (fewest + (real * (most - fewest) as f64) as u64).max(1);
            let l1 = fill * curves as f64 * (w + h);
            let counts = (fewest, curves, most);
            pick_in_cut_cells(counts, (length * l1, l1), (x0, y0, w, h), [n0, n1, n2, n3])?;
        }
    }

    // The left edge less its margin is 2136.99996, which GPUI's f32 rounds up to a whole pixel.
    #[test]
    fn a_cut_bracket_is_held_to_the_box_gpui_sizes_in_f32() {
        let at = (2136.503867092152, 0.0, 41.49646714796048, 2024.174365774883);
        pick_in_cut_bracket((31, 35, 41), 35431.832125903624, at, [1.0, -1.0, 1.0, -1.0]).unwrap();
    }

    #[test]
    fn a_bracket_and_charge_match_the_hand_count() {
        // 100 x 100 at (10, 10), exact reach: d is 102 x 102; narrow 101.008 keeps 16 px cells.
        let clip = Rect::new(0.0, 0.0, 2560.0, 1600.0);
        let b = Rect::new(10.0, 10.0, 110.0, 110.0);
        // Ten curves, no length: U = 10 (320 + 128) + 49 * 95, t = 1187, so 32 px is the last fit.
        let tight = bracket(10, 100.0, 100.0, 0.0, 0.0);
        assert_eq!(tight, Some(Bracket::new(4, 5)), "non-vacuous bracket");
        // S1(32) = 30 listings * 32^2 + 102^2 beats S1(16) and stays under S2 = 11 * 102^2.
        assert_eq!(
            shade(10, b, 0.0, clip, 0.0, tight),
            30 * 32 * 32 + 102 * 102,
            "S1 wins"
        );
        // One long curve: the bound is vacuous, so c_hi is the loop end on grown, 128.
        let long = bracket(1, 100.0, 100.0, 1.0e6, 0.0);
        assert_eq!(long, Some(Bracket::new(4, 7)), "vacuous bracket");
        // S1 peaks at 16 * 32^2 + 102^2 = 26788 over S2 = 2 * 102^2.
        assert_eq!(
            shade(1, b, 1.0e6, clip, 0.0, long),
            2 * 102 * 102,
            "S2 wins"
        );
    }

    #[test]
    fn a_price_carries_the_shade_of_its_own_bracket() {
        let clip = Rect::new(0.0, 0.0, 2560.0, 1600.0);
        let b = Rect::new(10.0, 10.0, 110.0, 110.0);
        let exact = path_cost(10, b, 0.0, clip);
        assert_eq!(
            exact.shade,
            shade(10, b, 0.0, clip, 0.0, bracket(10, 100.0, 100.0, 0.0, 0.0)),
            "fresh"
        );
        let near = path_cost_near(10, b, 0.0, clip);
        let br = bracket(10, 100.0, 100.0, 0.0, NEAR_PX);
        assert_eq!(near.shade, shade(10, b, 0.0, clip, NEAR_PX, br), "near");
        assert_eq!(
            near,
            path_cost_near_in(10, b, 0.0, clip, br),
            "near is near_in with its bracket"
        );
        assert_eq!(
            near.bytes,
            path_cost_near_in(10, b, 0.0, clip, None).bytes,
            "bytes ignore the bracket"
        );
    }

    #[test]
    fn a_set_off_the_canvas_shades_nothing() {
        let clip = Rect::new(0.0, 0.0, 2560.0, 1600.0);
        let far = Rect::new(5000.0, 5000.0, 5100.0, 5100.0);
        let br = bracket(4, 100.0, 100.0, 100.0, NEAR_PX);
        assert_eq!(
            shade(4, far, 100.0, clip, NEAR_PX, br),
            0,
            "d misses the clip"
        );
    }

    #[test]
    fn non_finite_input_shades_at_the_maximum() {
        let clip = Rect::new(0.0, 0.0, 10.0, 10.0);
        let unit = Rect::new(0.0, 0.0, 1.0, 1.0);
        assert_eq!(bracket(1, f64::NAN, 1.0, 1.0, NEAR_PX), None, "NaN side");
        assert_eq!(
            bracket(1, 1.0, 1.0, f64::INFINITY, NEAR_PX),
            None,
            "infinite length"
        );
        let br = bracket(1, 1.0, 1.0, 1.0, NEAR_PX);
        let endless = Rect::new(f64::NEG_INFINITY, 0.0, 1.0, 1.0);
        assert_eq!(
            shade(1, endless, 1.0, clip, NEAR_PX, br),
            u64::MAX,
            "infinite bounds"
        );
        assert_eq!(
            shade(1, unit, f64::NAN, clip, NEAR_PX, br),
            u64::MAX,
            "NaN length"
        );
        assert_eq!(
            shade(1, unit, 1.0, clip, NEAR_PX, None),
            u64::MAX,
            "no bracket"
        );
    }

    #[test]
    fn a_shade_past_u64_saturates() {
        let clip = Rect::new(0.0, 0.0, 2560.0, 1600.0);
        let br = bracket(u64::MAX, 2560.0, 1600.0, 0.0, 0.0);
        assert!(br.is_some(), "a finite box brackets");
        assert_eq!(
            shade(u64::MAX, clip, 0.0, clip, 0.0, br),
            u64::MAX,
            "saturates"
        );
    }

    /// Pools of `bytes` and `shade`, with a solo cap of 1000 and no room for labels.
    fn pools(bytes: u64, shade: u64) -> Pools {
        Pools::new(0, bytes, shade, 1000)
    }

    #[test]
    fn what_fits_shrinks_by_what_each_grant_took() {
        let mut left = pools(100, 50);
        assert!(left.fits(100, 0), "an exact fit is a fit");
        assert!(!left.fits(101, 0), "one byte over is not");
        let c = Cost::new(Detail::Full, 60, 1, 0, 10, 1);
        assert_eq!(left.grant(&c), Grant::new(Detail::Full, false));
        assert!(left.fits(40, 40), "60 bytes and 10 shade are gone");
        assert!(!left.fits(41, 40), "bytes checked");
        assert!(!left.fits(40, 41), "shade checked");
    }

    #[test]
    fn the_solo_cap_is_what_fits_until_some_item_is_granted_shade() {
        let mut left = pools(u64::MAX, 50);
        assert!(left.fits(0, 1000), "the solo cap, not the pool");
        assert!(!left.fits(0, 1001), "and no more than it");
        left.grant(&Cost::new(Detail::Full, 1, 1, 0, 0, 0));
        assert!(left.fits(0, 1000), "a grant without shade leaves it");
        left.grant(&Cost::new(Detail::Full, 0, 0, 0, 1001, 1001));
        assert!(left.fits(0, 1000), "so does an item cut to a dot");
        left.grant(&Cost::new(Detail::Full, 0, 0, 0, 1, 1));
        assert!(left.fits(0, 49), "the pool, less the one granted");
        assert!(!left.fits(0, 50), "the solo cap is gone");
    }

    #[test]
    fn the_slot_and_the_reserve_are_the_sizes_the_limits_were_set_for() {
        // Spelled out, because every other test takes them from the constants.
        assert_eq!(SHADE_SOLO_MAX, 8_589_934_592);
        assert_eq!(SHADE_CUT_MAX, 67_108_864);
    }

    #[test]
    fn the_slot_pays_a_first_item_the_pool_cannot_and_the_pool_its_outline() {
        // Full charge, outline, and the shade left of 100.
        for (full, outline, want) in [(101, 30, 70), (101, 100, 0), (101, 101, 100)] {
            let mut left = pools(100, 100);
            let grant = left.grant(&Cost::new(Detail::Full, 60, 1, 0, full, outline));
            assert_eq!(grant.detail, Detail::Full);
            let got = left.left();
            assert_eq!((got.shade, got.slot), (want, false), "{full} and {outline}");
            assert_eq!((got.bytes, got.solo), (40, false));
        }
        let mut left = pools(100, 100);
        left.grant(&Cost::new(Detail::Full, 60, 1, 0, 100, 30));
        assert_eq!((left.left().shade, left.left().slot), (0, true), "it fits");
    }

    #[test]
    fn a_first_cut_leaves_the_pool_its_reserve_or_goes_to_the_slot() {
        let reserve = SHADE_MAX - SHADE_CUT_MAX;
        let mut left = Pools::default();
        assert!(left.keeps_reserve(reserve) && !left.keeps_reserve(reserve + 1));
        assert!(!left.keeps_reserve(u64::MAX));
        // An outline that charges more than the cut takes no more than the cut would.
        let cut = Cost::new(Detail::Full, 60, 1, 3, reserve + 1, SHADE_MAX);
        assert_eq!(left.grant_from_slot(&cut), Grant::new(Detail::Full, true));
        let got = left.left();
        assert_eq!((got.shade, got.slot), (SHADE_CUT_MAX - 1, false));
        assert_eq!(got.bytes, PATH_BYTES_MAX - 60);
        assert_eq!((got.glyphs, got.solo), (GLYPHS_MAX - 3, false));
        assert!(
            left.keeps_reserve(SHADE_CUT_MAX),
            "a later cut has its own cap"
        );
    }

    #[test]
    fn an_upgrade_refunds_the_outline_and_takes_the_slot_and_leaves_the_pool() {
        // 100 bytes and 3 glyphs, of which an outline or a dot above took `was`.
        let start = || Pools::new(3, 100, 50, 1000);
        let top = Cost::new(Detail::Full, 10, 1, 0, 40, 4);
        let mut spent = start();
        spent.grant(&top);
        let outline = Cost::new(Detail::Full, 95, 5, 0, 1000, 8);
        let was = spent.grant(&outline);
        assert_eq!(was, Grant::new(Detail::Simple, false));
        let before = spent.left();
        assert_eq!((before.bytes, before.shade), (85, 2));
        let over = Cost::new(Detail::Full, 91, 5, 0, 1000, 8);
        assert_eq!(spent.upgrade(was, &over), None, "a byte short");
        let dear = Cost::new(Detail::Full, 90, 5, 0, 1001, 8);
        assert_eq!(spent.upgrade(was, &dear), None, "past the slot");
        assert_eq!(spent.left(), before, "a refusal changes nothing");
        let fits = Cost::new(Detail::Full, 90, 5, 0, 1000, 8);
        let full = Grant::new(Detail::Full, false);
        assert_eq!(spent.upgrade(was, &fits), Some(full));
        let after = Left {
            bytes: 0,
            slot: false,
            ..before
        };
        assert_eq!(spent.left(), after);
        let free = Cost::new(Detail::Full, 0, 0, 0, 1, 1);
        assert_eq!(spent.upgrade(was, &free), None, "one slot");
    }

    #[test]
    fn an_upgraded_dot_holds_no_bytes_and_gets_a_label_only_if_glyphs_are_left() {
        for (glyphs, label) in [(3, true), (4, false)] {
            let mut left = Pools::new(3, 100, 50, 1000);
            let dot = Grant::new(Detail::Dot, false);
            let cost = Cost::new(Detail::Full, 100, 5, glyphs, 900, 60);
            assert_eq!(
                left.upgrade(dot, &cost),
                Some(Grant::new(Detail::Full, label))
            );
            assert_eq!(left.left().bytes, 0);
            assert_eq!(left.left().glyphs, if label { 0 } else { 3 });
        }
        // A label it already has is not paid for twice.
        let mut left = Pools::new(3, 100, 50, 1000);
        let cost = Cost::new(Detail::Full, 100, 5, 3, 1001, 20);
        let was = left.grant(&cost);
        assert_eq!(was, Grant::new(Detail::Simple, true));
        let cost = Cost::new(Detail::Full, 100, 5, 3, 1000, 20);
        assert_eq!(
            left.upgrade(was, &cost),
            Some(Grant::new(Detail::Full, true))
        );
        assert_eq!((left.left().bytes, left.left().glyphs), (0, 0));
    }

    #[test]
    fn a_cut_is_raised_on_its_slot_price_up_to_that_prices_own_limit() {
        let was = Grant::new(Detail::Simple, false);
        let cut = |bytes, shade| Cost::new(Detail::Full, bytes, 7, 0, shade, 40);
        let start = || {
            let mut left = Pools::default();
            assert_eq!(left.grant(&cut(PATH_BYTES_MAX + 1, 1)), was);
            left
        };
        let mut left = start();
        let before = left.left();
        let over = cut(60, SHADE_SLOT_CUT_MAX + 1);
        assert_eq!(left.upgrade_cut(was, &over), None, "one over the limit");
        assert!(
            left.slot_holds(was, &over),
            "though the slot itself holds more"
        );
        let large = cut(PATH_BYTES_MAX + 1, SHADE_SLOT_CUT_MAX);
        assert_eq!(left.upgrade_cut(was, &large), None, "a byte short");
        assert_eq!(left.left(), before, "a refusal changes nothing");
        // Its own outline's seven bytes count towards the cut's.
        let most = cut(PATH_BYTES_MAX, SHADE_SLOT_CUT_MAX);
        let full = Some(Grant::new(Detail::Full, false));
        assert_eq!(
            left.upgrade_cut(was, &most),
            full,
            "the limit itself is granted"
        );
        let after = Left {
            bytes: 0,
            slot: false,
            ..before
        };
        assert_eq!(
            left.left(),
            after,
            "the slot pays, and the pool nothing more"
        );
        assert_eq!(left.upgrade_cut(was, &cut(0, 1)), None, "one slot");
    }

    /// The cost of an item with an outline of seven bytes and a cut of `bytes` and `shade`.
    fn cut_of(bytes: u64, glyphs: usize, shade: u64) -> Cost {
        Cost::new(Detail::Full, bytes, 7, glyphs, shade, 40)
    }

    /// What the slot's payer and a small item hold in [`beneath_a_payer`].
    const HELD: u64 = 1_500;

    /// Pools after the slot paid for a cut, the pool for a small item, and an item with a label of
    /// `glyphs` beneath them got its outline, which holds seven bytes more; and that item's grant.
    fn beneath_a_payer(glyphs: usize) -> (Pools, Grant) {
        let mut left = Pools::new(3, PATH_BYTES_MAX, SHADE_MAX, SHADE_SOLO_MAX);
        let payer = Cost::new(Detail::Full, HELD - 500, 5, 0, 1 << 30, 40);
        left.grant_from_slot(&payer);
        left.grant(&Cost::new(Detail::Full, 500, 1, 0, 40, 4));
        let was = left.grant(&cut_of(PATH_BYTES_MAX, glyphs, 1));
        assert_eq!(was.detail, Detail::Simple);
        assert_eq!(left.left().bytes, PATH_BYTES_MAX - HELD - 7);
        (left, was)
    }

    #[test]
    fn a_second_cut_is_raised_beside_the_payer_up_to_each_limit() {
        assert_eq!(SHARE_BYTES_MAX, 48 * 1024 * 1024);
        // The second cut's bytes, shade and line, then the payer's shade and line, each pair adding
        // up to its limit. The bytes are those of the whole frame, less the outline given back.
        let most = [
            SHARE_BYTES_MAX - HELD,
            SHADE_SLOT_CUT_MAX - 900,
            SHADE_SLOT_LINE_MAX - 70,
            900,
            70,
        ];
        let raise = |[bytes, shade, line, used_shade, used_line]: [u64; 5]| {
            let (mut left, was) = beneath_a_payer(0);
            let before = left.left();
            let used = SlotUse::new(used_line, used_shade);
            let grant = left.share_cut(was, &cut_of(bytes, 0, shade), line, used);
            (grant, before, left.left())
        };
        let (grant, before, after) = raise(most);
        assert_eq!(grant, Some(Grant::new(Detail::Full, false)));
        let want = Left {
            bytes: PATH_BYTES_MAX - SHARE_BYTES_MAX,
            shared: true,
            ..before
        };
        assert_eq!(after, want, "the shade pool pays nothing");
        for (which, name) in ["bytes", "shade", "line", "payer's shade", "payer's line"]
            .into_iter()
            .enumerate()
        {
            for value in [most[which] + 1, u64::MAX] {
                let mut over = most;
                over[which] = value;
                let (grant, before, after) = raise(over);
                assert_eq!(grant, None, "{name} of {value}");
                assert_eq!(after, before, "{name}: a refusal changes nothing");
            }
        }
    }

    #[test]
    fn nothing_is_raised_beside_a_free_slot_or_a_second_time() {
        let used = SlotUse::new(1, 1);
        let mut free = Pools::default();
        let was = free.grant(&cut_of(PATH_BYTES_MAX + 1, 0, 1));
        let before = free.left();
        assert!(before.slot && !free.slot_spent());
        assert_eq!(free.share_cut(was, &cut_of(60, 0, 1), 1, used), None);
        assert_eq!(free.left(), before, "a free slot");
        let (mut left, was) = beneath_a_payer(0);
        assert!(left.slot_spent());
        let second = left.share_cut(was, &cut_of(60, 0, 1), 1, used);
        assert_eq!(second, Some(Grant::new(Detail::Full, false)));
        let before = left.left();
        assert_eq!(left.share_cut(was, &cut_of(60, 0, 1), 1, used), None);
        assert_eq!(left.left(), before, "a third cut");
    }

    #[test]
    fn a_second_cut_keeps_its_label_and_gets_one_only_if_glyphs_are_left() {
        let used = SlotUse::new(1, 1);
        // Three glyphs in all, and the label it had at Simple is not paid for twice.
        let (mut left, was) = beneath_a_payer(3);
        assert_eq!((was.label, left.left().glyphs), (true, 0));
        let second = left.share_cut(was, &cut_of(60, 3, 1), 1, used);
        assert_eq!(second, Some(Grant::new(Detail::Full, true)));
        assert_eq!(left.left().glyphs, 0);
        // A dot holds no bytes and no label.
        for (glyphs, label) in [(3, true), (4, false)] {
            let (mut left, _) = beneath_a_payer(0);
            let (dot, before) = (Grant::new(Detail::Dot, false), left.left());
            let second = left.share_cut(dot, &cut_of(60, glyphs, 1), 1, used);
            assert_eq!(second, Some(Grant::new(Detail::Full, label)));
            assert_eq!(left.left().bytes, before.bytes - 60);
            assert_eq!(left.left().glyphs, if label { 0 } else { 3 });
        }
    }

    #[test]
    fn the_frame_pools_are_the_ones_allocate_hands_out() {
        let left = Pools::default();
        assert!(left.fits(PATH_BYTES_MAX, SHADE_SOLO_MAX));
        assert!(!left.fits(PATH_BYTES_MAX + 1, 0));
        assert!(!left.fits(0, SHADE_SOLO_MAX + 1));
        let label = |glyphs| Pools::default().grant(&Cost::new(Detail::Full, 0, 0, glyphs, 0, 0));
        assert!(label(GLYPHS_MAX).label);
        assert!(!label(GLYPHS_MAX + 1).label);
    }

    #[test]
    fn a_frame_looks_at_fills_until_they_total_the_limit() {
        let mut left = Pools::default();
        assert!(left.may_look(), "a fresh frame may look");
        left.look(FILL_SUBPATHS_MAX - 1);
        assert!(left.may_look(), "one under the limit still looks");
        left.look(1);
        assert!(!left.may_look(), "at the limit it stops");
        left.look(u64::MAX);
        assert!(!left.may_look(), "the total saturates");
        assert!(
            left.fits(PATH_BYTES_MAX, SHADE_SOLO_MAX),
            "looking takes nothing from the other pools"
        );
    }

    #[test]
    fn a_cut_bracket_and_charge_match_the_hand_count() {
        // Ten curves for certain in a 100 px box: the narrow side is 99.008, the wide one 104.008.
        let (br, u) = cut_bracket(10, 10, 100.0, 100.0, 0.0).unwrap();
        // 10 (320 + 128) + 49 * 95 at 16 px against 10 (320 + 512) + 16 * 95 at 32 px.
        assert_eq!(u, 9135.0, "16 px is the cheapest");
        // t = 1187: 32 px cells still cost no more than that, 64 px ones do.
        assert_eq!(br, Bracket::new(4, 5));
        let clip = Rect::new(0.0, 0.0, 2560.0, 1600.0);
        let b = Rect::new(10.0, 10.0, 110.0, 110.0);
        // 30 listings of 32 x 32 beat 2 U + 20 * 32 * 32; the visible area is 104 x 104.
        assert_eq!(
            cut_cost(10, 10, b, 0.0, clip).shade,
            30 * 32 * 32 + 104 * 104,
            "every listing at a whole cell"
        );
        // A hundred to three hundred curves reach 32 px, where 3 n A is 921,600 but U, 300 * 448
        // + 49 * 95 at 16 px, allows less.
        assert_eq!(
            cut_cost(300, 100, b, 0.0, clip).shade,
            2 * (300 * 448 + 49 * 95) + 600 * 32 * 32 + 104 * 104,
            "GPUI's own cost"
        );
    }

    #[test]
    fn the_slots_cells_drop_a_size_only_when_a_finer_one_always_costs_less() {
        let cells = |most, fewest, w, h, l1| {
            let (loose, _) = cut_bracket(most, fewest, w, h, l1).unwrap();
            (loose, cut_cells(most, fewest, w, h, l1).unwrap())
        };
        // A full screen of hatching: too many cells at 32 px, and 128 px quadruples each listing's
        // area while it halves their number at best.
        let screen = cells(40_000, 20_000, 5120.0, 2812.0, 8.0e6);
        assert_eq!(screen, (Bracket::new(6, 7), Bracket::new(6, 6)));
        // 200 to 2,000 curves of up to 200,000 px: few long ones go to 32 px and many short ones to
        // 16, so both stay, and the sizes above do not.
        let tie = cells(2000, 200, 1000.0, 1000.0, 2.0e5);
        assert_eq!(tie, (Bracket::new(4, 8), Bracket::new(4, 5)));
        let pick = |curves, l1| gpui_pick(curves, l1, 10.0, 10.0, 1010.0, 1010.0);
        assert_eq!((pick(2000, 0.0), pick(200, 2.0e5)), (16.0, 32.0));
        // Boxes that hold 4,096 cells or a few more, by where their edges fall: the first size GPUI
        // considers differs, so it stays although it loses to the finer one.
        for (side, l1, lo) in [(1021.0, 1.0e5, 4), (2045.0, 1.0e6, 5)] {
            let edge = cells(5000, 2000, side, side, l1);
            assert_eq!(edge, (Bracket::new(lo, lo + 2), Bracket::new(lo, lo + 1)));
        }
        // Along a box 20 px high a size twice as large has twice the area, not four times.
        let (_, thin) = cells(300, 200, 4000.0, 20.0, 2.0e5);
        assert_eq!(thin, Bracket::new(4, 9));
        assert_eq!(gpui_pick(200, 2.0e5, 0.0, 10.0, 4000.0, 30.0), 128.0);
    }

    #[test]
    fn a_cuts_slot_price_matches_the_hand_count() {
        let clip = Rect::new(0.0, 0.0, 2560.0, 1600.0);
        let b = Rect::new(10.0, 10.0, 110.0, 110.0);
        let canvas = 2560 * 1600;
        // 900 listings, and a hundred more for the length, each at a whole 16 px cell.
        assert_eq!(cut_slot_shade(300, 100, b, 0.0, clip), 900 * 256 + canvas);
        assert_eq!(
            cut_slot_shade(300, 300, b, 1599.0, clip),
            1000 * 256 + canvas
        );
        // Ten curves may go to 32 px cells too, and the dearer size is charged.
        assert_eq!(cut_slot_shade(10, 10, b, 0.0, clip), 30 * 1024 + canvas);
    }

    #[test]
    fn a_cuts_line_matches_the_hand_count() {
        // Many curves stay in 16 px cells, and the length counts once for each px of one.
        assert_eq!(cut_line_shade(300, 100, 100.0, 100.0, 1000.25), 16_004);
        assert_eq!(cut_line_shade(300, 100, 100.0, 100.0, 1000.3), 16_005);
        // Ten curves may go to 32 px cells too, and the coarser size is charged.
        assert_eq!(cut_line_shade(10, 10, 100.0, 100.0, 1000.0), 32_000);
        assert_eq!(cut_line_shade(10, 10, 100.0, 100.0, 0.0), 0);
    }

    #[test]
    fn a_line_that_cannot_be_worked_out_is_the_maximum() {
        for bad in [f64::NAN, f64::INFINITY] {
            for (w, h, l1) in [(bad, 9.0, 9.0), (9.0, bad, 9.0), (9.0, 9.0, bad)] {
                assert_eq!(cut_line_shade(8, 8, w, h, l1), u64::MAX);
            }
        }
        assert_eq!(
            cut_line_shade(8, 8, 9.0, 9.0, 1.0e300),
            u64::MAX,
            "saturates"
        );
    }

    #[test]
    fn a_slot_price_that_cannot_be_worked_out_is_the_maximum() {
        let clip = Rect::new(0.0, 0.0, 2560.0, 1600.0);
        let b = Rect::new(0.0, 0.0, 100.0, 100.0);
        let price = |b, l1, clip| cut_slot_shade(8, 8, b, l1, clip);
        assert!(price(b, 400.0, clip) < SHADE_SLOT_CUT_MAX);
        for bad in [f64::NAN, f64::INFINITY] {
            assert_eq!(price(b, bad, clip), u64::MAX);
            let nowhere = Rect::new(bad, bad, bad, bad);
            assert_eq!(price(nowhere, 400.0, clip), u64::MAX);
            assert_eq!(price(b, 400.0, nowhere), u64::MAX);
        }
        let endless = Rect::new(0.0, 0.0, f64::INFINITY, 100.0);
        assert_eq!(price(endless, 400.0, clip), u64::MAX);
        assert_eq!(
            cut_slot_shade(u64::MAX, 8, b, 400.0, clip),
            u64::MAX,
            "saturates"
        );
    }

    #[test]
    fn the_slots_limits_on_a_cut_are_the_ones_measured() {
        assert_eq!(SHADE_SLOT_CUT_MAX, 6_400_000_000);
        assert_eq!(SHADE_SLOT_LINE_MAX, 2_147_483_648);
        // `Pools::upgrade` checks the slot itself too.
        const { assert!(SHADE_SLOT_CUT_MAX <= SHADE_SOLO_MAX) };
    }

    #[test]
    fn a_cut_without_a_curve_floor_brackets_every_cell_and_keeps_the_cap() {
        let (br, _) = cut_bracket(8, 0, 100.0, 3.0, 206.0).unwrap();
        assert_eq!(br, Bracket::new(4, 7), "up to the first cell past the box");
        let clip = Rect::new(0.0, 0.0, 2560.0, 1600.0);
        let cost = cut_cost(8, 0, Rect::new(10.0, 10.0, 110.0, 13.0), 206.0, clip);
        assert_eq!(cost.shade, 9 * 104 * 7, "no pixel evaluates a curve twice");
    }

    #[test]
    fn a_cut_off_the_canvas_shades_nothing_and_a_non_finite_one_is_the_maximum() {
        let clip = Rect::new(0.0, 0.0, 2560.0, 1600.0);
        let off = Rect::new(5000.0, 5000.0, 5100.0, 5100.0);
        assert_eq!(cut_cost(8, 8, off, 400.0, clip).shade, 0);
        let on = Rect::new(0.0, 0.0, 100.0, 100.0);
        assert_eq!(cut_cost(8, 8, on, f64::NAN, clip), PathCost::MAX);
        assert_eq!(cut_cost(8, 8, on, f64::INFINITY, clip), PathCost::MAX);
        let endless = Rect::new(0.0, 0.0, f64::INFINITY, 100.0);
        assert_eq!(cut_cost(8, 8, endless, 400.0, clip), PathCost::MAX);
        let nowhere = Rect::new(f64::NAN, f64::NAN, f64::NAN, f64::NAN);
        assert_eq!(cut_cost(8, 8, on, 400.0, nowhere), PathCost::MAX);
    }

    #[test]
    fn a_cut_past_its_cap_is_granted_only_while_the_solo_limit_is_free() {
        let mut left = Pools::default();
        assert!(
            left.fits_cut(PATH_BYTES_MAX, SHADE_SOLO_MAX),
            "alone it may"
        );
        assert!(!left.fits_cut(PATH_BYTES_MAX + 1, 0), "bytes checked");
        assert!(!left.fits_cut(0, SHADE_SOLO_MAX + 1), "shade checked");
        left.grant(&Cost::new(Detail::Full, 0, 0, 0, 1, 1));
        assert!(left.fits_cut(0, SHADE_CUT_MAX), "the cap itself is granted");
        assert!(!left.fits_cut(0, SHADE_CUT_MAX + 1), "one over is not");
        assert!(left.fits(0, SHADE_CUT_MAX + 1), "though the pool holds it");
        left.grant(&Cost::new(Detail::Full, 0, 0, 0, SHADE_MAX - 10, 1));
        assert!(!left.fits_cut(0, 10), "nor what no longer fits");
        assert!(left.fits_cut(0, 9));
    }

    #[test]
    fn the_first_refused_cut_ends_cutting_and_nothing_else() {
        let mut left = Pools::default();
        assert!(left.may_cut(), "a fresh frame may cut");
        left.end_cuts();
        assert!(!left.may_cut());
        assert!(left.may_look() && left.fits(PATH_BYTES_MAX, SHADE_SOLO_MAX));
    }
}
