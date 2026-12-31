//! The frame budget's rule written a second time, over prices worked out afresh, and the checks
//! that hold the planner to it.

use super::hatch_cut::{CANVAS, Shaped, anchor, at_notch, centred, fresh_cut, panned, plan_with};
use super::slot_price::{slot_line_of, slot_shade_of, without_sharing, without_the_closer_price};
use super::*;
use crate::viewer::budget::{SHADE_SLOT_CUT_MAX, SHADE_SLOT_LINE_MAX, SHARE_BYTES_MAX};

/// Path bytes and shade.
pub(super) type Price = (u64, u64);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Rule {
    /// One pool, which the first shaded item may overdraw.
    NoSlot,
    /// The slot beside the pool, which may raise one item whose fill the pass looked at.
    Slot,
    /// And if it is still free, one item whose fill the pass skipped.
    Late,
    /// And if it is still free, the one item whose cut was refused, at that cut's closer price.
    Closer,
    /// And if the slot has paid for another item's cut, that same item beside it, when the two are
    /// within the limits of one: the planner's rule.
    Shared,
}

/// Every price the rule may ask of one item.
#[derive(Clone, Copy, Debug)]
pub(super) struct Asked {
    pub(super) natural: Detail,
    pub(super) whole: Price,
    /// The rough outline without the fill.
    pub(super) rest: Price,
    pub(super) simple: Price,
    /// None without a fill, or inside the canvas.
    pub(super) cut: Option<Price>,
    /// That cut at what it charges the free slot; None when `cut` is.
    pub(super) closer: Option<Price>,
    /// The line that cut draws; 0 when there is none.
    pub(super) line: u64,
    /// The size of its fill, if it has one to paint.
    subpaths: Option<u64>,
    glyphs: usize,
}

/// What the rule granted one item.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Step {
    pub(super) detail: Detail,
    pub(super) cut: bool,
    label: bool,
    pub(super) paid: Price,
    pub(super) looked: bool,
    /// The pools after its turn.
    pub(super) left: Left,
}

#[derive(Debug)]
pub(super) struct Replay {
    /// The grants of the pass, topmost first.
    pub(super) pass: Vec<Step>,
    /// `pass`, with the later item the slot raised.
    pub(super) steps: Vec<Step>,
    /// The item the slot paid, and whether it was the first one shaded.
    pub(super) slot: Option<(usize, bool)>,
    /// The item whose fill was looked at after the pass, raised or not.
    pub(super) late: Option<usize>,
    /// What was left once it had been.
    late_left: Option<Left>,
    /// The item whose cut was refused, if it ends the frame without its hatching.
    pub(super) refused: Option<usize>,
    /// The item the slot paid on its cut's closer price.
    pub(super) closer: Option<usize>,
    /// The item raised to its cut beside the one the slot paid.
    pub(super) shared: Option<usize>,
    pub(super) end: Left,
    /// Cuts priced and not painted.
    unpainted: usize,
}

/// Raises an item granted `s` to the first of `forms`, each a price and whether it is cut, that the
/// slot and what `end` has left can pay. Whether one could.
fn raise(i: &Asked, s: &mut Step, end: &mut Left, forms: &[Option<(Price, bool)>]) -> bool {
    let room = end.bytes + s.paid.0;
    let ok = |c: &Price| c.0 <= room && c.1 <= SHADE_SOLO_MAX;
    let Some(&(price, cut)) = forms.iter().flatten().find(|(c, _)| ok(c)) else {
        return false;
    };
    (end.slot, end.bytes) = (false, room - price.0);
    if !s.label && (1..=end.glyphs).contains(&i.glyphs) {
        end.glyphs -= i.glyphs;
        s.label = true;
    }
    (s.detail, s.cut, s.paid) = (Detail::Full, cut, price);
    true
}

/// `i`'s cut at its closer price, when that is within its own two limits.
fn closer_of(i: &Asked) -> Option<(Price, bool)> {
    let within = |c: &Price| c.1 <= SHADE_SLOT_CUT_MAX && i.line <= SHADE_SLOT_LINE_MAX;
    i.closer.filter(within).map(|c| (c, true))
}

/// Runs `rule` over `items`, topmost first, from `bytes`.
fn replay(items: &[Asked], bytes: u64, rule: Rule) -> Replay {
    let mut left = Left {
        bytes,
        ..Pools::default().left()
    };
    let (mut pass, mut slot, mut refused) = (Vec::new(), None, None);
    for (at, i) in items.iter().enumerate() {
        let was = left;
        let limit = if was.solo { SHADE_SOLO_MAX } else { was.shade };
        let fits = |c: Price| c.0 <= was.bytes && c.1 <= limit;
        let (mut full, mut cut, mut looked) = (i.whole, false, false);
        if let Some(subpaths) = i.subpaths
            && fits(i.rest)
            && was.looked < FILL_SUBPATHS_MAX
        {
            looked = true;
            left.looked += subpaths;
            let cheap = i.whole.1 <= SHADE_WHOLE_MAX && fits(i.whole);
            if let Some(c) = i.cut.filter(|_| !cheap && was.cutting) {
                cut = fits(c) && (was.solo || c.1 <= SHADE_CUT_MAX);
                if cut {
                    full = c;
                } else {
                    left.cutting = false;
                    refused = Some((at, c));
                }
            }
        }
        let hatched = i.subpaths.is_none() || looked;
        let (detail, paid) = if i.natural == Detail::Full && hatched && fits(full) {
            (Detail::Full, full)
        } else if i.natural != Detail::Dot && fits(i.simple) {
            (Detail::Simple, i.simple)
        } else {
            (Detail::Dot, (0, 0))
        };
        left.bytes -= paid.0;
        // The slot pays a first item past the pool, or whose cut would leave under the reserve.
        let short = cut && paid.1 + SHADE_CUT_MAX > was.shade;
        if rule != Rule::NoSlot && was.solo && (paid.1 > was.shade || short) {
            slot = Some((at, true));
            left.slot = false;
            let outline = i.simple.1.min(paid.1);
            left.shade = was.shade.checked_sub(outline).unwrap_or(was.shade);
        } else {
            left.shade = was.shade.saturating_sub(paid.1);
        }
        left.solo &= paid.1 == 0;
        let label = detail != Detail::Dot && (1..=was.glyphs).contains(&i.glyphs);
        left.glyphs -= if label { i.glyphs } else { 0 };
        pass.push(Step {
            detail,
            cut,
            label,
            paid,
            looked,
            left,
        });
    }
    let (mut steps, mut end) = (pass.clone(), left);
    let mut unpainted = usize::from(refused.is_some());
    // After the pass: the topmost refused item with a form that fits what nobody took.
    for (at, (i, s)) in items.iter().zip(&mut steps).enumerate() {
        let refused_fill = s.looked && s.detail != Detail::Full && i.whole.1 > SHADE_CUT_MAX;
        if rule == Rule::NoSlot || !end.slot || !refused_fill {
            continue;
        }
        let own_cut = refused.filter(|r| r.0 == at).map(|r| (r.1, true));
        let cheap = (i.whole.1 <= SHADE_WHOLE_MAX).then_some((i.whole, false));
        let forms = [cheap, own_cut, Some((i.whole, false))];
        if raise(i, s, &mut end, &forms) {
            slot = Some((at, false));
            unpainted -= usize::from(s.cut);
        }
    }
    // Then, for the slot still free, the topmost item whose outline alone kept its fill from being
    // looked at: one look, and no other item if it cannot be paid for.
    let may_look =
        !matches!(rule, Rule::NoSlot | Rule::Slot) && end.slot && end.looked < FILL_SUBPATHS_MAX;
    let skipped = |(i, s): (&Asked, &Step)| {
        let unseen = i.natural == Detail::Full && i.subpaths.is_some() && !s.looked;
        let shade = SHADE_CUT_MAX + 1..=SHADE_SOLO_MAX;
        unseen && shade.contains(&i.rest.1) && i.rest.0 <= end.bytes + s.paid.0
    };
    let late = items.iter().zip(&steps).position(skipped);
    let late = late.filter(|_| may_look);
    if let Some(at) = late {
        let (i, s) = (&items[at], &mut steps[at]);
        s.looked = true;
        end.looked += i.subpaths.unwrap();
        let cheap = (i.whole.1 <= SHADE_WHOLE_MAX).then_some((i.whole, false));
        let cut = i.cut.filter(|_| end.cutting).map(|c| (c, true));
        // The cheap whole form comes first, so a cut is priced only if that does not fit.
        if raise(i, s, &mut end, &[cheap]) {
            slot = Some((at, false));
        } else {
            if raise(i, s, &mut end, &[cut, Some((i.whole, false))]) {
                slot = Some((at, false));
            }
            if let Some((c, _)) = cut.filter(|_| !s.cut) {
                end.cutting = false;
                unpainted += 1;
                refused = Some((at, c));
            }
        }
    }
    let late_left = late.map(|_| end);
    // Last of all, the refused cut at its closer price, which has two limits of its own.
    let mut closer = None;
    let mut refused = refused.map(|r| r.0);
    refused = refused.filter(|at| steps[*at].detail != Detail::Full);
    if let Some(at) = refused.filter(|_| matches!(rule, Rule::Closer | Rule::Shared) && end.slot) {
        let (i, s) = (&items[at], &mut steps[at]);
        if i.whole.1 > SHADE_CUT_MAX && raise(i, s, &mut end, &[closer_of(i)]) {
            (slot, closer, refused) = (Some((at, false)), Some(at), None);
            unpainted -= 1;
        }
    }
    // And beside a payer that is cut, that same item, last of all.
    let mut shared = None;
    if let (Rule::Shared, Some(at)) = (rule, refused)
        && let Some((payer, _)) = slot
        && beside(items, &steps, payer, at) == Ok(())
        && raise(
            &items[at],
            &mut steps[at],
            &mut end,
            &[closer_of(&items[at])],
        )
    {
        (shared, refused, end.shared) = (Some(at), None, true);
        unpainted -= 1;
    }
    Replay {
        pass,
        steps,
        slot,
        late,
        late_left,
        refused,
        closer,
        shared,
        end,
        unpainted,
    }
}

/// Why an item whose cut was refused is not raised beside the slot's payer.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Apart {
    /// Hatching it whole charges so little that the slot leaves it alone.
    Cheap,
    /// The payer is an outline or paints whole.
    NotCut,
    Line,
    Shade,
    Bytes,
}

/// Whether the item `at` may be raised to its cut beside `payer`, once every item paints as
/// `steps` has it: both are cuts, they are within the slot's limits together, and all that the
/// frame then paints is within its own limit of memory.
fn beside(items: &[Asked], steps: &[Step], payer: usize, at: usize) -> Result<(), Apart> {
    let (paid, asks) = (&items[payer], &items[at]);
    if asks.whole.1 <= SHADE_CUT_MAX {
        return Err(Apart::Cheap);
    }
    let (true, Some(used), Some(more)) = (steps[payer].cut, paid.closer, asks.closer) else {
        return Err(Apart::NotCut);
    };
    if paid.line.saturating_add(asks.line) > SHADE_SLOT_LINE_MAX {
        return Err(Apart::Line);
    }
    if used.1.saturating_add(more.1) > SHADE_SLOT_CUT_MAX {
        return Err(Apart::Shade);
    }
    let others = steps.iter().enumerate().filter(|(i, _)| *i != at);
    let others: u64 = others.map(|(_, s)| s.paid.0).sum();
    if others.saturating_add(more.0) > SHARE_BYTES_MAX {
        return Err(Apart::Bytes);
    }
    Ok(())
}

/// An item that is `whole` with its hatching and `outline` without, with no cut to try.
fn hatched(whole: Price, outline: Price) -> Asked {
    Asked {
        natural: Detail::Full,
        whole,
        rest: outline,
        simple: outline,
        cut: None,
        closer: None,
        line: 0,
        subpaths: Some(10),
        glyphs: 0,
    }
}

/// The details `rule` grants `items`, topmost first, from `bytes`, and the shade left.
fn granted(items: &[Asked], bytes: u64, rule: Rule) -> (Vec<Detail>, u64) {
    let r = replay(items, bytes, rule);
    (r.steps.iter().map(|s| s.detail).collect(), r.end.shade)
}

const BIG: u64 = SHADE_MAX * 2;

#[test]
fn the_replay_raises_one_refused_item_once_the_others_have_their_bytes() {
    use Detail::{Dot, Full, Simple};
    let (top, small) = (hatched((10, 100), (1, 10)), hatched((10, 90), (1, 9)));
    let big = hatched((60, BIG), (5, 50));
    let items = [top, big, big, small];
    let left = SHADE_MAX - 100 - 50 - 50 - 90;
    let no_slot = (vec![Full, Simple, Simple, Full], left);
    assert_eq!(granted(&items, 100, Rule::NoSlot), no_slot);
    // 100 less 10, 5 and 10 leaves 75, the upper box's own 5 among them.
    let raised = (vec![Full, Full, Simple, Full], left);
    assert_eq!(granted(&items, 85, Rule::Slot), raised, "just enough");
    assert_eq!(granted(&items, 84, Rule::Slot), no_slot, "a byte short");
    // A whole charge at the floor leaves the slot alone, one past it does not.
    for (shade, want) in [(SHADE_CUT_MAX, Dot), (SHADE_CUT_MAX + 1, Full)] {
        let spends = hatched((1, SHADE_MAX - 5), (0, 0));
        let low = hatched((1, shade), (0, 6));
        let mut low = [spends, low];
        low[1].rest = (0, 0);
        assert_eq!(granted(&low, 100, Rule::Slot), (vec![Full, want], 5));
    }
}

#[test]
fn the_replay_charges_a_first_item_past_the_pool_to_the_slot() {
    use Detail::{Dot, Full};
    let (big, small) = (hatched((60, BIG), (5, 50)), hatched((10, 90), (1, 9)));
    let items = [big, small, big];
    let no_slot = (vec![Full, Dot, Dot], 0);
    assert_eq!(granted(&items, 100, Rule::NoSlot), no_slot);
    let (details, left) = granted(&items, 100, Rule::Slot);
    assert_eq!(details, [Full, Full, Detail::Simple], "one slot");
    assert_eq!(left, SHADE_MAX - 50 - 90 - 50, "its outline is on the pool");
    // A cut the pool holds goes to the slot only when it would leave under the reserve.
    for (over, from_slot) in [(0, false), (1, true)] {
        let mut cut = hatched((60, SHADE_WHOLE_MAX + 1), (5, 50));
        cut.cut = Some((20, SHADE_MAX - SHADE_CUT_MAX + over));
        let r = replay(&[cut], 100, Rule::Slot);
        assert_eq!(r.slot.is_some(), from_slot);
        assert!(r.steps[0].cut && r.end.shade >= SHADE_CUT_MAX);
    }
}

#[test]
fn the_replay_raises_a_cheap_fill_whole_before_it_takes_the_refused_cut() {
    // The top leaves the box 60 of 70 bytes, its own outline's among them.
    let top = hatched((10, 100), (1, 10));
    let dear = SHADE_WHOLE_MAX + 1;
    for (whole, bytes, cut, paid) in [
        (SHADE_WHOLE_MAX, 70, false, 60),
        (SHADE_WHOLE_MAX, 69, true, 20),
        (dear, 70, true, 20),
    ] {
        let mut low = hatched((60, whole), (5, 50));
        low.cut = Some((20, SHADE_CUT_MAX + 1));
        let r = replay(&[top, low], bytes, Rule::Slot);
        let s = r.steps[1];
        assert_eq!(
            (r.slot, r.pass[1].detail),
            (Some((1, false)), Detail::Simple)
        );
        let got = (s.detail, s.cut, s.paid.0);
        assert_eq!(got, (Detail::Full, cut, paid), "{whole} in {bytes} bytes");
    }
}

/// The items `replay` ends with at Full, and the one it looked at late, from `bytes`.
fn late(items: &[Asked], bytes: u64) -> (Vec<usize>, Option<usize>) {
    let r = replay(items, bytes, Rule::Late);
    let full = r.steps.iter().enumerate();
    let full = full.filter(|(_, s)| s.detail == Detail::Full);
    (full.map(|(at, _)| at).collect(), r.late)
}

/// A box at its rim: its outline alone charges more than the pool, its cut fits the slot.
fn at_the_rim() -> Asked {
    let mut item = hatched((60, SHADE_SOLO_MAX * 9), (5, 50));
    (item.rest, item.cut) = ((6, BIG), Some((20, BIG + 1)));
    item
}

#[test]
fn the_replay_looks_once_more_for_the_free_slot() {
    let (top, rim) = (hatched((10, 100), (1, 10)), at_the_rim());
    assert_eq!(late(&[top, rim], 100), (vec![0, 1], Some(1)));
    let r = replay(&[top, rim, rim], 100, Rule::Late);
    assert_eq!((r.slot, r.unpainted), (Some((1, false)), 0));
    assert_eq!(r.end.shade, SHADE_MAX - 100 - 50 - 50, "each keeps its due");
    assert_eq!((r.steps[1].paid.0, r.end.bytes), (20, 100 - 10 - 20 - 5));
    let master = replay(&[top, rim, rim], 100, Rule::Slot);
    assert_eq!((master.late, master.slot), (None, None));
    // Its outline at the floor, or past the slot, is no reason to look.
    for (shade, looks) in [
        (SHADE_CUT_MAX, false),
        (SHADE_CUT_MAX + 1, true),
        (SHADE_SOLO_MAX, true),
        (SHADE_SOLO_MAX + 1, false),
    ] {
        let spends = hatched((1, SHADE_MAX - 60), (0, 0));
        let mut low = rim;
        low.rest.1 = shade;
        let got = late(&[spends, low], 100).1;
        assert_eq!(got, looks.then_some(1), "an outline of {shade}");
    }
}

#[test]
fn the_replay_leaves_the_slot_when_a_late_look_is_not_allowed() {
    let (top, rim) = (hatched((10, 100), (1, 10)), at_the_rim());
    // Taken by a first item, and by one the pass looked at and refused.
    let first = hatched((10, BIG), (1, 10));
    assert_eq!(late(&[first, rim], 100), (vec![0], None));
    let refused = hatched((10, BIG), (1, 10));
    assert_eq!(late(&[top, refused, rim], 100), (vec![0, 1], None));
    // The look limit reached, and one subpath short of it.
    for (subpaths, want) in [(FILL_SUBPATHS_MAX, None), (FILL_SUBPATHS_MAX - 1, Some(1))] {
        let mut many = top;
        many.subpaths = Some(subpaths);
        assert_eq!(late(&[many, rim], 100).1, want, "after {subpaths}");
    }
    // Memory: 10 for the top, and 6 for the outline or 20 for the cut.
    assert_eq!(late(&[top, rim], 30), (vec![0, 1], Some(1)));
    assert_eq!(late(&[top, rim], 29), (vec![0], Some(1)), "a byte short");
    assert_eq!(late(&[top, rim], 15), (vec![0], None), "no outline fits");
}

#[test]
fn the_replay_tries_no_second_item_after_a_late_look_fails() {
    let (top, rim) = (hatched((10, 100), (1, 10)), at_the_rim());
    let mut dear = rim;
    dear.cut = Some((20, SHADE_SOLO_MAX + 1));
    let r = replay(&[top, dear, rim], 100, Rule::Late);
    assert_eq!((r.slot, r.late, r.unpainted), (None, Some(1), 1));
    assert!(!r.end.cutting && r.end.slot);
    let master = replay(&[top, dear, rim], 100, Rule::Slot);
    let paid = |r: &Replay| r.steps.iter().map(|s| s.paid).collect::<Vec<_>>();
    assert_eq!(paid(&r), paid(&master));
    // Without a cut to try only the whole form is left, and the cheap one comes before the cut.
    for (whole, cut, want) in [
        (SHADE_WHOLE_MAX, Some((20, BIG)), Some(false)),
        (SHADE_WHOLE_MAX + 1, Some((20, BIG)), Some(true)),
        (SHADE_SOLO_MAX, None, Some(false)),
        (SHADE_SOLO_MAX + 1, None, None),
    ] {
        let mut low = rim;
        (low.whole.1, low.cut) = (whole, cut);
        let r = replay(&[top, low], 100, Rule::Late);
        assert_eq!(r.slot.map(|_| r.steps[1].cut), want, "{whole} or {cut:?}");
    }
}

/// A box whose cut is dear on the first price and `closer` on the second, too dear whole.
fn large(closer: u64) -> Asked {
    let mut item = hatched((60, SHADE_SOLO_MAX + 1), (5, 50));
    (item.cut, item.closer) = (Some((20, SHADE_SOLO_MAX + 1)), Some((20, closer)));
    item
}

#[test]
fn the_replay_tries_a_refused_cut_last_on_its_closer_price() {
    let (top, low) = (hatched((10, 100), (1, 10)), hatched((10, 90), (1, 9)));
    // Up to the closer price's own limit, and with every byte it needs: 100 less 10 and 10 leaves
    // the box 80, its outline's 5 among them.
    for (shade, bytes, want) in [
        (SHADE_SLOT_CUT_MAX, 100, true),
        (SHADE_SLOT_CUT_MAX + 1, 100, false),
        (SHADE_SLOT_CUT_MAX, 40, true),
        (SHADE_SLOT_CUT_MAX, 39, false),
    ] {
        let items = [top, large(shade), low];
        let old = replay(&items, bytes, Rule::Late);
        assert_eq!((old.slot, old.steps[1].detail), (None, Detail::Simple));
        let r = replay(&items, bytes, Rule::Closer);
        assert_eq!(r.closer, want.then_some(1), "{shade} in {bytes} bytes");
        assert_eq!((r.steps[0], r.steps[2]), (old.steps[0], old.steps[2]));
        assert_eq!(r.unpainted, usize::from(!want));
        if want {
            assert_eq!(r.steps[1].paid, (20, shade));
            assert_eq!(r.end.shade, old.end.shade, "the slot pays");
        }
    }
    // Nor may it draw more line than its limit, however low its price.
    for (line, want) in [
        (SHADE_SLOT_LINE_MAX, true),
        (SHADE_SLOT_LINE_MAX + 1, false),
    ] {
        let item = Asked { line, ..large(BIG) };
        let r = replay(&[top, item, low], 100, Rule::Closer);
        assert_eq!(
            (r.closer, r.unpainted),
            (want.then_some(1), usize::from(!want))
        );
    }
    // Every form there was before comes first.
    for (whole, cut, cuts) in [
        (SHADE_WHOLE_MAX, SHADE_SOLO_MAX + 1, false),
        (SHADE_SOLO_MAX, SHADE_SOLO_MAX + 1, false),
        (SHADE_SOLO_MAX, SHADE_SOLO_MAX, true),
    ] {
        let mut item = large(BIG);
        (item.whole.1, item.cut) = (whole, Some((20, cut)));
        let r = replay(&[top, item], 100, Rule::Closer);
        assert_eq!((r.slot, r.closer), (Some((1, false)), None));
        assert_eq!(r.steps[1].cut, cuts, "{whole} and {cut}");
    }
}

#[test]
fn the_replay_gives_the_closer_price_to_the_one_item_whose_cut_was_refused() {
    let (top, box_) = (hatched((10, 100), (1, 10)), large(BIG));
    let r = replay(&[top, box_, box_], 200, Rule::Closer);
    assert_eq!(r.closer, Some(1), "one slot, and the upper box has it");
    assert_eq!(r.steps[2].detail, Detail::Simple);
    // The upper one's cut is past every limit. That ended cutting, so the lower one has no cut.
    let r = replay(&[top, large(u64::MAX), box_], 200, Rule::Closer);
    assert_eq!((r.slot, r.closer), (None, None));
    // The lower one has the slot, raised whole, and keeps it.
    let lower = hatched((60, BIG), (5, 50));
    let items = [top, box_, lower];
    let old = replay(&items, 200, Rule::Late);
    assert_eq!((old.slot, old.closer), (Some((2, false)), None));
    let new = replay(&items, 200, Rule::Closer);
    assert_eq!((new.slot, new.closer), (old.slot, None));
    assert_eq!((new.steps, new.end), (old.steps, old.end));
}

#[test]
fn the_replay_tries_the_closer_price_on_a_late_look_too() {
    let (top, mut rim) = (hatched((10, 100), (1, 10)), at_the_rim());
    rim.cut = Some((20, SHADE_SOLO_MAX + 1));
    for (shade, want) in [(SHADE_SLOT_CUT_MAX, true), (SHADE_SLOT_CUT_MAX + 1, false)] {
        rim.closer = Some((20, shade));
        let r = replay(&[top, rim], 100, Rule::Closer);
        assert_eq!((r.late, r.closer), (Some(1), want.then_some(1)), "{shade}");
        // Refused at its first price it ends cutting, though it may be painted in the end.
        assert_eq!((r.end.cutting, r.unpainted), (false, usize::from(!want)));
        assert_eq!(replay(&[top, rim], 100, Rule::Late).slot, None);
    }
    (rim.closer, rim.line) = (Some((20, BIG)), SHADE_SLOT_LINE_MAX + 1);
    let r = replay(&[top, rim], 100, Rule::Closer);
    assert_eq!((r.slot, r.closer, r.end.cutting), (None, None, false));
    rim.line = 0;
    // A whole fill the slot can pay comes first here as well, and the refused cut ends cutting.
    (rim.whole.1, rim.closer) = (SHADE_SOLO_MAX, Some((20, BIG)));
    let r = replay(&[top, rim], 100, Rule::Closer);
    assert_eq!((r.slot, r.closer), (Some((1, false)), None));
    assert!(!r.steps[1].cut && !r.end.cutting);
}

#[test]
fn rule_taken_from_above() {
    let top = hatched((10, 100), (1, 10));
    // Skipped by the pass: its outline is over the pool. The slot can pay it whole.
    let mut upper = hatched((60, BIG + 1), (5, 50));
    upper.rest = (6, BIG);
    let items = [top, upper, large(BIG)];
    let old = replay(&items, 200, Rule::Late);
    assert_eq!(old.slot, Some((1, false)));
    let new = replay(&items, 200, Rule::Closer);
    assert_eq!(
        new.slot, old.slot,
        "the lower box took the upper one's slot"
    );
}

#[test]
fn the_replay_keeps_the_slot_for_a_late_item_beneath_the_refused_cut() {
    let (top, mut lower) = (hatched((10, 100), (1, 10)), hatched((60, BIG + 1), (5, 50)));
    lower.rest = (6, BIG);
    let items = [top, large(BIG), lower];
    let old = replay(&items, 200, Rule::Late);
    assert_eq!((old.slot, old.refused), (Some((2, false)), Some(1)));
    let new = replay(&items, 200, Rule::Closer);
    assert_eq!((new.slot, new.closer), (old.slot, None));
    assert_eq!((new.steps, new.end), (old.steps, old.end));
}

#[test]
fn the_replay_raises_the_refused_cut_once_a_late_look_fails_or_may_not_be_made() {
    // The upper box is skipped by the pass, and too dear for the slot once it is looked at.
    let (top, mut upper) = (hatched((10, 100), (1, 10)), at_the_rim());
    upper.cut = None;
    let r = replay(&[top, upper, large(BIG)], 200, Rule::Closer);
    assert_eq!((r.late, r.closer), (Some(1), Some(2)));
    assert_eq!((r.steps[1].detail, r.unpainted), (Detail::Simple, 0));
    // The large box is the last fill the frame may look at.
    let mut many = top;
    many.subpaths = Some(FILL_SUBPATHS_MAX - 1);
    let r = replay(&[many, large(BIG), at_the_rim()], 200, Rule::Closer);
    assert_eq!((r.late, r.closer), (None, Some(1)));
    assert!(r.end.looked >= FILL_SUBPATHS_MAX);
}

/// A box whose cut the slot pays for as the frame's first item.
fn paid_cut(closer: u64, line: u64) -> Asked {
    let mut item = large(closer);
    (item.cut, item.line) = (Some((20, BIG)), line);
    item
}

#[test]
fn the_replay_raises_the_refused_cut_beside_a_cut_payer() {
    let low = hatched((10, 90), (1, 9));
    let [line, shade] = [SHADE_SLOT_LINE_MAX, SHADE_SLOT_CUT_MAX].map(|most| most / 2);
    // Up to each limit of the two together, and one past it. The payer holds 20 bytes, the small
    // item 10 and an outline 5.
    let room = SHARE_BYTES_MAX - 30;
    for (more, want) in [
        ((room, shade, line), Ok(())),
        ((room + 1, shade, line), Err(Apart::Bytes)),
        ((room, shade + 1, line), Err(Apart::Shade)),
        ((room, shade, line + 1), Err(Apart::Line)),
    ] {
        let mut second = large(more.1);
        (second.closer, second.line) = (Some((more.0, more.1)), more.2);
        let items = [paid_cut(shade, line), second, low];
        let old = replay(&items, PATH_BYTES_MAX, Rule::Closer);
        assert_eq!((old.slot, old.refused), (Some((0, true)), Some(1)));
        let r = replay(&items, PATH_BYTES_MAX, Rule::Shared);
        assert_eq!(beside(&items, &old.steps, 0, 1), want, "{more:?}");
        assert_eq!(r.shared, want.ok().map(|()| 1), "{more:?}");
        assert_eq!((r.slot, r.closer), (old.slot, None));
        assert_eq!((r.steps[0], r.steps[2]), (old.steps[0], old.steps[2]));
        assert_eq!(r.unpainted, usize::from(want.is_err()));
        if want.is_ok() {
            assert_eq!((r.steps[1].cut, r.steps[1].paid), (true, (more.0, more.1)));
            let end = Left {
                bytes: PATH_BYTES_MAX - SHARE_BYTES_MAX,
                shared: true,
                ..old.end
            };
            assert_eq!(r.end, end, "nothing else is charged");
        } else {
            assert_eq!((r.steps, r.end), (old.steps, old.end));
        }
    }
}

#[test]
fn the_replay_raises_nothing_beside_a_payer_that_is_not_cut_and_no_third_box() {
    let second = large(BIG);
    // Painted whole, and an outline past the pool.
    let whole = hatched((20, BIG), (5, 50));
    let mut outline = hatched((20, SHADE_SOLO_MAX + 1), (5, BIG));
    outline.rest = outline.simple;
    for (payer, detail) in [(whole, Detail::Full), (outline, Detail::Simple)] {
        let r = replay(&[payer, second], PATH_BYTES_MAX, Rule::Shared);
        assert_eq!((r.slot, r.steps[0].detail), (Some((0, true)), detail));
        assert_eq!(r.shared, None, "{detail:?}");
    }
    // Its own line past the limit, though the first price of its cut was granted.
    let long = paid_cut(BIG, SHADE_SLOT_LINE_MAX + 1);
    let r = replay(&[long, second], PATH_BYTES_MAX, Rule::Shared);
    assert_eq!((r.slot, r.shared), (Some((0, true)), None));
    // Of two boxes beneath the payer the upper one was refused its cut, so it alone is raised.
    let items = [paid_cut(BIG, 0), second, second];
    let r = replay(&items, PATH_BYTES_MAX, Rule::Shared);
    assert_eq!((r.shared, r.steps[2].detail), (Some(1), Detail::Simple));
    // A free slot pays for the box itself, and nothing is shared.
    let top = hatched((10, 100), (1, 10));
    let r = replay(&[top, second], PATH_BYTES_MAX, Rule::Shared);
    assert_eq!((r.closer, r.shared, r.end.shared), (Some(1), None, false));
}

/// A price cache holding at most `cap` records, or the app's own.
fn cache(cap: Option<usize>) -> PriceCache {
    cap.map_or_else(PriceCache::default, PriceCache::with_cap)
}

/// The prices of `planned`'s items, topmost first. Each has a cache of `cap` records to itself: a
/// shared one would fill up on fills the planner never looked at, and price the rest too high.
fn prices_of(
    planned: &[Planned<'_>],
    scene: &Scene,
    board: &Board,
    view: View,
    cap: Option<usize>,
) -> Vec<Asked> {
    let clip = clip_of(view);
    let sum = |sets: &[Priced]| {
        let t = total(sets);
        (t.bytes, t.shade)
    };
    let asked = |p: &Planned<'_>| {
        let mut prices = cache(cap);
        prices.begin(Key::new(scene.generation(), view.camera.zoom, view.scale));
        let (rough, simple) = every_set(p, board, view, &mut prices, &mut Culls::default());
        let fills = list_sets(p.v.geometry, List::Fill);
        let filled = p.item.detail == Detail::Full && !fills.is_empty();
        let rest = sum(&rough[if filled { fills.len() } else { 0 }..]);
        let crosses = filled && !within(item_reach(&p.v, view), clip);
        let made = crosses.then(|| {
            let (e, at) = (board.get(p.item.id).unwrap(), anchor(p.v.origin, view));
            fills
                .iter()
                .fold((rest, rest, 0), |(cut, closer, line), set| {
                    let made = fresh_cut(set, e, p.v.origin, view);
                    let (cost, shade) = (made.cost(at, clip), slot_shade_of(&made, at, clip));
                    let and = |a: Price, shade| {
                        let bytes = a.0.saturating_add(cost.bytes);
                        (bytes, a.1.saturating_add(shade))
                    };
                    let line = slot_line_of(&made, at).saturating_add(line);
                    (and(cut, cost.shade), and(closer, shade), line)
                })
        });
        let line = made.map_or(0, |m| m.2);
        let (cut, closer) = made.map(|m| (m.0, m.1)).unzip();
        Asked {
            natural: p.item.detail,
            whole: sum(&rough),
            rest,
            simple: sum(&simple),
            cut,
            closer,
            line,
            subpaths: filled.then(|| u64::from(subpaths_of(fills))),
            glyphs: p.cost.glyphs,
        }
    };
    planned.iter().rev().map(asked).collect()
}

pub(super) fn rank(detail: Detail) -> u8 {
    match detail {
        Detail::Full => 2,
        Detail::Simple => 1,
        Detail::Dot | _ => 0,
    }
}

/// The checks of one test's frames, and how many of each kind it saw, so that no test passes on
/// views that miss the rule.
#[derive(Debug, Default)]
pub(super) struct Seen {
    /// The records its price caches may hold; None for the app's own cap.
    cap: Option<usize>,
    /// Whether it plans with the closer price switched off.
    off: bool,
    /// Views in which the closer price would have raised an item, had it been on.
    pub(super) turned_off: usize,
    /// Views whose first shaded item the slot paid.
    pub(super) first: usize,
    /// Those among them that it paid to keep the pool's reserve.
    pub(super) reserve: usize,
    /// First cuts the pool paid.
    pub(super) pool_cuts: usize,
    /// Views in which the slot raised a later item.
    pub(super) later: usize,
    /// Those among them whose item was a dot.
    dots: usize,
    /// Those among `later` whose item's fill was looked at only after the pass.
    pub(super) late: usize,
    /// Those among `later` whose item was raised on its cut's closer price.
    pub(super) closer: usize,
    /// Views in which the closer price could have paid for a refused cut, had another item not had
    /// the slot.
    pub(super) gave_way: usize,
    /// Views in which an item was raised beside the slot's payer.
    pub(super) shared: usize,
    /// Views in which the refused item stayed as it was beside a payer: for a payer that is not cut,
    /// for the line of the two, their shade and the frame's bytes.
    pub(super) apart: [usize; 4],
}

/// One checked frame, topmost item first: the planner's grants, and the replays it was held to.
pub(super) struct Checked {
    pub(super) ids: Vec<String>,
    pub(super) items: Vec<Asked>,
    pub(super) grants: Vec<Grant>,
    pub(super) no_slot: Replay,
    /// The frame as it was without the closer price.
    pub(super) old: Replay,
    /// The frame as it was with nothing raised beside the slot's payer.
    pub(super) alone: Replay,
    pub(super) want: Replay,
    /// The same frame without a memory limit.
    pub(super) unlimited: Replay,
    /// The item the slot paid, and whether it was the first one shaded.
    pub(super) slot: Option<(usize, bool)>,
}

impl Checked {
    /// The place of the item `id`, if it is in view.
    pub(super) fn at(&self, id: &str) -> Option<usize> {
        self.ids.iter().position(|i| i == id)
    }
}

impl Seen {
    /// Checks as a price cache does that is full from the start, so that no set is culled.
    pub(super) fn full_cache() -> Self {
        Self {
            cap: Some(0),
            ..Self::default()
        }
    }

    /// Checks plans made with the closer price switched off, against the rule without it.
    pub(super) fn switched_off() -> Self {
        Self {
            off: true,
            ..Self::default()
        }
    }

    /// Plans one view and asserts what every frame must keep to.
    pub(super) fn check(
        &mut self,
        name: &str,
        scene: &Scene,
        board: &Board,
        view: View,
    ) -> Checked {
        let cap = self.cap;
        let made = || plan_with(cache(cap), scene, board, view);
        // First the frame with nothing raised beside the slot's payer, held to all it ever was.
        let (planned, prices, cuts) = if self.off {
            without_the_closer_price(made)
        } else {
            without_sharing(made)
        };
        if self.cap == Some(0) {
            assert_eq!(prices.records(), 0, "{name}");
        }
        let items = prices_of(&planned, scene, board, view, self.cap);
        let no_slot = replay(&items, PATH_BYTES_MAX, Rule::NoSlot);
        let no_late = replay(&items, PATH_BYTES_MAX, Rule::Slot);
        let old = replay(&items, PATH_BYTES_MAX, Rule::Late);
        let mut want = replay(&items, PATH_BYTES_MAX, Rule::Closer);
        if self.off {
            self.turned_off += usize::from(want.closer.is_some());
            want = replay(&items, PATH_BYTES_MAX, Rule::Late);
        }
        let top: Vec<&Planned<'_>> = planned.iter().rev().collect();
        held_to(name, &top, &items, &want, &cuts);
        self.all_but_the_closer_item(name, &top, &items, &old, &want);
        self.all_but_the_late_item(name, &top, &no_late, &want);

        // Down to a first item the slot paid, the frame is the one without a slot. When it raised
        // a later one, that holds for every other item, memory included.
        let first = want.slot.filter(|s| s.1).map(|s| s.0);
        let later = want.slot.filter(|s| !s.1).map(|s| s.0);
        let same = first.map_or(top.len(), |at| at + 1);
        for (at, (p, old)) in top.iter().zip(&no_slot.steps).enumerate().take(same) {
            let got = (p.grant, p.route == Route::Cut);
            if later == Some(at) {
                assert_eq!(got.0.detail, Detail::Full, "{name} #{at}");
                assert_ne!(old.detail, Detail::Full, "{name} #{at}");
                self.dots += usize::from(old.detail == Detail::Dot);
                continue;
            }
            let old = (Grant::new(old.detail, old.label), old.cut);
            assert_eq!(got, old, "{name} #{at} {}: {:?}", p.item.id, items[at]);
        }
        self.first += usize::from(first.is_some());
        self.later += usize::from(later.is_some());
        // What shade does beneath it shows only without a memory limit.
        let unlimited = self.beneath_a_first_item(name, &items);

        let shade: u64 = planned.iter().map(granted_shade).sum();
        assert!(shade <= SHADE_SOLO_MAX + SHADE_MAX, "{name}: {shade}");

        // A first cut the pool paid leaves the reserve.
        let shaded = top.iter().find(|p| !p.left.solo);
        let pool_cut = |p: &&&Planned<'_>| p.route == Route::Cut && p.raised.is_none();
        if let Some(p) = shaded.filter(pool_cut).filter(|p| p.left.slot) {
            assert!(p.left.shade >= SHADE_CUT_MAX, "{name}: {:?}", p.left);
            self.pool_cuts += 1;
        }

        // Then the frame as it is, against its own rule and against that other frame.
        let (now, prices, cuts) = if self.off {
            without_the_closer_price(made)
        } else {
            made()
        };
        if self.cap == Some(0) {
            assert_eq!(prices.records(), 0, "{name}");
        }
        let alone = want;
        let rule = if self.off { Rule::Late } else { Rule::Shared };
        let want = replay(&items, PATH_BYTES_MAX, rule);
        let now: Vec<&Planned<'_>> = now.iter().rev().collect();
        held_to(name, &now, &items, &want, &cuts);
        self.all_but_the_shared_item(name, [&top, &now], &items, &alone, &want);
        Checked {
            ids: now.iter().map(|p| p.item.id.to_string()).collect(),
            grants: now.iter().map(|p| p.grant).collect(),
            slot: want.slot,
            items,
            no_slot,
            old,
            alone,
            want,
            unlimited,
        }
    }

    /// Asserts what the last step may do to a frame, `was` before it and `now` after it, both topmost
    /// first: at most one item differs, the one whose cut was refused. It goes from below Full to
    /// that cut at its closer price and keeps its label, so nothing hatched is lost; it and the
    /// payer, a hatched cut, are within the limits of one; and of the pools only bytes and glyphs go.
    fn all_but_the_shared_item(
        &mut self,
        name: &str,
        [was, now]: [&[&Planned<'_>]; 2],
        items: &[Asked],
        alone: &Replay,
        want: &Replay,
    ) {
        let paid = |p: &Planned<'_>| (granted_bytes(p), granted_shade(p));
        assert_eq!(was.len(), now.len(), "{name}");
        let mut differ = Vec::new();
        for (at, (was, now)) in was.iter().zip(now).enumerate() {
            assert_eq!(was.item.id, now.item.id, "{name} #{at}");
            let hatched = |p: &Planned<'_>| p.grant.detail == Detail::Full;
            assert!(!hatched(was) || hatched(now), "{name} #{at}: lost hatching");
            let got = |p: &Planned<'_>| (p.grant, p.route, paid(p), p.fill, p.left);
            if got(was) != got(now) {
                differ.push(at);
            }
        }
        assert_eq!(differ, Vec::from_iter(want.shared), "{name}: what differs");
        let slot = (want.slot, want.closer, want.late);
        assert_eq!(slot, (alone.slot, alone.closer, alone.late), "{name}");
        let mut end = alone.end;
        if let Some(at) = want.shared {
            let (was, now) = (was[at], now[at]);
            assert_eq!(alone.refused, Some(at), "{name} #{at}");
            assert_ne!(was.grant.detail, Detail::Full, "{name} #{at}");
            let got = (now.grant.detail, now.route, Some(paid(now)));
            assert_eq!(got, (Detail::Full, Route::Cut, items[at].closer), "{name}");
            assert!(now.grant.label || !was.grant.label, "{name} #{at}: label");
            let gained = now.grant.label && !was.grant.label;
            end.glyphs -= if gained { now.cost.glyphs } else { 0 };
            end.bytes = end.bytes + paid(was).0 - paid(now).0;
            end.shared = true;

            let (payer, _) = want.slot.unwrap();
            assert!(
                want.steps[payer].cut,
                "{name} #{payer}: the payer is no cut"
            );
            assert!(items[payer].line + items[at].line <= SHADE_SLOT_LINE_MAX);
            let slot = |at: usize| items[at].closer.unwrap().1;
            assert!(slot(payer) + slot(at) <= SHADE_SLOT_CUT_MAX, "{name}");
            assert!(PATH_BYTES_MAX - want.end.bytes <= SHARE_BYTES_MAX, "{name}");
            self.shared += 1;
        } else if let (Some(at), Some((payer, _))) = (alone.refused, alone.slot)
            && let Err(why) = beside(items, &alone.steps, payer, at)
        {
            let kinds = [Apart::NotCut, Apart::Line, Apart::Shade, Apart::Bytes];
            let kind = kinds.iter().position(|k| *k == why);
            kind.into_iter().for_each(|kind| self.apart[kind] += 1);
        }
        assert_eq!(want.end, end, "{name}: the end of the frame");
    }

    /// Asserts that the closer price takes nothing from the frame there was without it. If that frame
    /// spent the slot, it is the same to the last pool; if not, only the item whose cut was refused
    /// may differ, from below Full to that cut.
    fn all_but_the_closer_item(
        &mut self,
        name: &str,
        top: &[&Planned<'_>],
        items: &[Asked],
        old: &Replay,
        want: &Replay,
    ) {
        assert_eq!(want.late, old.late, "{name}: another late look");
        let mut end = old.end;
        for (at, (p, was)) in top.iter().zip(&old.steps).enumerate() {
            let paid = (granted_bytes(p), granted_shade(p));
            if want.closer == Some(at) {
                assert_eq!(old.slot, None, "{name} #{at}: took a slot that was spent");
                assert_eq!(old.refused, Some(at), "{name} #{at}");
                assert_ne!(was.detail, Detail::Full, "{name} #{at}");
                let now = (p.grant.detail, p.route, Some(paid));
                assert_eq!(now, (Detail::Full, Route::Cut, items[at].closer), "{name}");
                assert!(p.grant.label || !was.label, "{name} #{at}: lost its label");
                let gained = p.grant.label && !was.label;
                end.glyphs -= if gained { p.cost.glyphs } else { 0 };
                (end.bytes, end.slot) = (end.bytes + was.paid.0 - paid.0, false);
                continue;
            }
            let got = (p.grant, p.route == Route::Cut, paid);
            let was = (Grant::new(was.detail, was.label), was.cut, was.paid);
            assert_eq!(got, was, "{name} #{at} {}", p.item.id);
        }
        assert_eq!(want.end, end, "{name}: the end of the frame");
        if want.closer.is_none() {
            assert_eq!(want.slot, old.slot, "{name}: who has the slot");
        }
        self.closer += usize::from(want.closer.is_some());
        let left = old.pass.last().map_or(0, |s| s.left.bytes);
        let could = |at: &usize| {
            let room = left + old.pass[*at].paid.0;
            closer_of(&items[*at]).is_some_and(|(price, _)| price.0 <= room)
        };
        let waits = old.refused.filter(|_| old.slot.is_some()).filter(could);
        self.gave_way += usize::from(waits.is_some());
    }

    /// Asserts that the late look changes no item but the one it raises: every other one paints and
    /// pays what it does without that step, and what is left at the end differs by that item alone.
    fn all_but_the_late_item(
        &mut self,
        name: &str,
        top: &[&Planned<'_>],
        master: &Replay,
        want: &Replay,
    ) {
        let late = want.late.filter(|at| want.slot == Some((*at, false)));
        // Or the closer price raised another item after that look, held to its own check.
        let raised = want.closer.or(late);
        let mut end = master.end;
        for (at, (p, old)) in top.iter().zip(&master.steps).enumerate() {
            let paid = (granted_bytes(p), granted_shade(p));
            if raised == Some(at) {
                assert_ne!(old.detail, Detail::Full, "{name} #{at}");
                assert_eq!(p.grant.detail, Detail::Full, "{name} #{at}");
                assert!(p.grant.label || !old.label, "{name} #{at}: lost its label");
                let gained = p.grant.label && !old.label;
                end.glyphs -= if gained { p.cost.glyphs } else { 0 };
                (end.bytes, end.slot) = (end.bytes + old.paid.0 - paid.0, false);
                continue;
            }
            let got = (p.grant, p.route == Route::Cut, paid);
            let old = (Grant::new(old.detail, old.label), old.cut, old.paid);
            assert_eq!(got, old, "{name} #{at} {}", p.item.id);
        }
        // One more fill looked at, and at most one refused cut, which ends cutting.
        if let Some(at) = want.late {
            let FillLook::Looked { subpaths } = top[at].fill else {
                panic!("{name} #{at}: {:?}", top[at].fill);
            };
            end.looked += subpaths;
            end.cutting &= want.end.cutting;
        }
        assert_eq!(want.end, end, "{name}: the end of the frame");
        self.late += usize::from(late.is_some());
    }

    /// Asserts that a first item paid by the slot costs nothing beneath it any detail. Returns the
    /// frame without a memory limit.
    fn beneath_a_first_item(&mut self, name: &str, items: &[Asked]) -> Replay {
        let new = replay(items, u64::MAX, Rule::Closer);
        let old = replay(items, u64::MAX, Rule::NoSlot);
        let Some((at, true)) = new.slot else {
            return new;
        };
        let steps = || old.pass.iter().zip(&new.pass).enumerate().skip(at);
        if old.pass[at].paid.1 > SHADE_MAX {
            // It emptied the one pool, so what shades a pixel beneath it was a dot.
            assert_eq!(old.pass[at].left.shade, 0, "{name}");
            for (i, (o, n)) in steps().skip(1) {
                let kept = rank(n.detail) >= rank(o.detail) || o.paid.1 == 0;
                assert!(kept, "{name} #{i}: {o:?}, {n:?}");
            }
            return new;
        }
        self.reserve += 1;
        assert!(new.pass[at].cut && old.pass[at].left.shade < SHADE_CUT_MAX);
        for (i, (o, n)) in steps() {
            if o.detail != n.detail {
                assert!(rank(n.detail) > rank(o.detail), "{name} #{i}: {o:?}, {n:?}");
                break;
            }
            assert!(n.left.shade >= o.left.shade, "{name} #{i}: {o:?}, {n:?}");
        }
        new
    }

    /// Checks every `every`th of the 440 views of a 4000 box at each board of `boards`.
    pub(super) fn sweep(&mut self, boards: &[(&str, Board)], every: usize) {
        let views = notch_views();
        for (name, board) in boards {
            let scene = Scene::build(board, &MEASURE);
            for (at, view) in views.iter().step_by(every) {
                self.check(&format!("{name}, {at}"), &scene, board, *view);
            }
        }
    }

    /// Every `every`th view of the fixtures: three zooms at both scales, each over `STEPS`' pans.
    pub(super) fn fixtures(&mut self, every: usize) {
        let mut n = 0;
        for (name, board) in &fixtures() {
            let scene = Scene::build(board, &MEASURE);
            for frame in [fitted, on_first_element, at_max_zoom] {
                for scale in [1.0, 2.0] {
                    let mut view = frame(&scene);
                    view.scale = scale;
                    for (dx, dy) in STEPS {
                        view.camera.pan(dx, dy);
                        n += 1;
                        if n % every == 0 {
                            let name = format!("{name} zoom {} x{scale}", view.camera.zoom);
                            self.check(&name, &scene, board, view);
                        }
                    }
                }
            }
        }
    }

    pub(super) fn stacks(&mut self, every: usize) {
        let boards = [
            ("one box", cross_hatched_boxes(1, 4000)),
            ("13 boxes", cross_hatched_boxes(13, 4000)),
            ("13 under a small box", stack_under_a_small_box()),
        ];
        self.sweep(&boards, every);
    }

    /// Every `every`th of 80 views of a sliver of one hatched box over another.
    pub(super) fn slivers(&mut self, every: usize) {
        let over = Shaped {
            at: (100, 100),
            size: (4000, 4000),
            style: FillStyle::Hachure,
            tenths: 10,
        };
        let board = with(hachured_box(1000), [over.item("over")]);
        let scene = Scene::build(&board, &MEASURE);
        for step in (0..80).step_by(every) {
            let (reach, scale) = (f64::from(step / 2) * 0.5, f64::from(step % 2 + 1));
            let corner = |side: f64| 100.5 - side / 60.0 + reach;
            let view = centred(CANVAS, scale, 30.0, (corner(CANVAS.0), corner(CANVAS.1)));
            self.check(&format!("sliver {step}"), &scene, &board, view);
        }
    }
}

/// Holds a frame to the replay `want`, topmost item first: every grant and what each left, the late
/// look, the end of the frame, its memory and glyphs, and the cuts it priced.
fn held_to(name: &str, top: &[&Planned<'_>], items: &[Asked], want: &Replay, cuts: &CutStore) {
    for (at, p) in top.iter().enumerate() {
        let (s, left) = (want.steps[at], want.pass[at].left);
        let got = (p.grant, p.route == Route::Cut, p.left);
        let want = (Grant::new(s.detail, s.label), s.cut, left);
        assert_eq!(got, want, "{name} #{at} {}: {:?}", p.item.id, items[at]);
    }
    let payers: Vec<usize> = (0..top.len()).filter(|at| top[*at].by_slot).collect();
    let slot = Vec::from_iter(want.slot.map(|s| s.0));
    assert_eq!(payers, slot, "{name}: who the slot paid for");

    // The slot's turn comes last, so only the end of the frame can show a wrong refund.
    let late = top.iter().position(|p| p.late.is_some());
    assert_eq!(late, want.late, "{name}: the item looked at late");
    let late_left = late.and_then(|at| top[at].late);
    assert_eq!(late_left, want.late_left, "{name}: after the late look");
    // Whatever raised an item came after every other step, a late look that failed included, and an
    // item raised beside the payer after that one.
    let raised = top.iter().filter_map(|p| p.raised).map(|r| r.left);
    let end = raised.max_by_key(|left| left.shared).or(late_left);
    let end = end.or(top.last().map(|p| p.left)).unwrap_or(want.end);
    assert_eq!(end, want.end, "{name}: the end of the frame");
    let sets = |p: &Planned<'_>| match p.grant.detail {
        Detail::Full => total(&p.rough).bytes,
        Detail::Simple => total(&p.simple).bytes,
        Detail::Dot | _ => 0,
    };
    let bytes: u64 = top.iter().map(|p| sets(p)).sum();
    let labelled = top.iter().filter(|p| p.grant.label);
    let glyphs: usize = labelled.map(|p| p.cost.glyphs).sum();
    let left = (
        PATH_BYTES_MAX.checked_sub(bytes),
        GLYPHS_MAX.checked_sub(glyphs),
    );
    assert_eq!(left, (Some(end.bytes), Some(end.glyphs)), "{name}");

    let unpainted = want.unpainted;
    assert!(unpainted <= 1, "{name}: {unpainted} cuts refused");
    let painted = top.iter().filter(|p| p.route == Route::Cut).count();
    assert_eq!(cuts.made(), painted + unpainted, "{name}: cuts priced");
}

pub(super) fn with(mut board: Board, items: impl IntoIterator<Item = BoardItem>) -> Board {
    for e in items {
        board.insert(e).unwrap();
    }
    board
}

/// The canvas of a window without the bar, in logical px.
pub(super) const TALL: (f64, f64) = (1280.0, 800.0);

/// Both canvases at both scales.
pub(super) fn windows() -> impl Iterator<Item = ((f64, f64), f64)> {
    let canvases = [CANVAS, TALL].into_iter();
    canvases.flat_map(|canvas| [1.0, 2.0].map(|scale| (canvas, scale)))
}

/// A 4000 box at every wheel notch from its fit, in every window, centred and panned a little.
fn notch_views() -> Vec<(String, View)> {
    let of = Scene::build(&cross_hatched_boxes(1, 4000), &MEASURE);
    let mut views = Vec::new();
    for notch in 0..=54 {
        for (canvas, scale) in windows() {
            for (x, y) in [(0.0, 0.0), (311.3, 127.7)] {
                let name = format!("{} x{scale} notch {notch} pan {x}", canvas.1);
                views.push((name, panned(at_notch(&of, canvas, scale, notch), x, y)));
            }
        }
    }
    views
}

#[test]
fn a_frame_keeps_its_guarantees_on_the_fixtures_and_on_stacks() {
    let mut seen = Seen::default();
    seen.fixtures(7);
    seen.stacks(41);
    seen.slivers(9);
    assert!(seen.reserve > 0 && seen.first > seen.reserve, "{seen:?}");
    assert!(seen.pool_cuts > 0, "{seen:?}");
    assert!(seen.dots > 0 && seen.later > seen.dots, "{seen:?}");
    assert!(seen.late > 0, "{seen:?}");
}

#[test]
#[ignore = "the full sweep of the sample above; run in release"]
fn a_frame_keeps_its_guarantees_on_every_fixture_and_stack() {
    let mut seen = Seen::default();
    seen.fixtures(1);
    seen.stacks(1);
    seen.slivers(1);
}
