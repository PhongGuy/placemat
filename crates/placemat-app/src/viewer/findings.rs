//! What the board banner says it found in the open board (labels holding hidden characters or
//! mixing lookalike scripts), which of them the user stepped to last, and whether the user
//! dismissed it. The state lives with the editor, so opening or reloading a board starts it
//! afresh.

use placemat_core::scene::{Camera, Framing, Rect};

/// The banner's state over a count of findings that edits may change at any time.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Findings {
    /// The index of the finding last shown, None before the first Show.
    shown: Option<usize>,
    /// The count when the user dismissed the banner; it returns only above this count.
    dismissed_at: Option<usize>,
}

impl Findings {
    /// Whether the banner shows for `count` findings: some exist and, after a dismissal, more
    /// than at the dismissal.
    pub fn visible(&self, count: usize) -> bool {
        count > 0 && self.dismissed_at.is_none_or(|at| count > at)
    }

    /// Hides the banner until the count rises above `count`.
    pub fn dismiss(&mut self, count: usize) {
        self.dismissed_at = Some(count);
    }

    /// The 1-based position of the finding last shown among `count`, clamped to the last one
    /// after edits removed some; None before the first Show or with no findings.
    pub fn position(&self, count: usize) -> Option<usize> {
        let shown = self.shown?;
        (count > 0).then(|| shown.min(count - 1) + 1)
    }

    /// Steps to the finding after the one last shown, wrapping to the first, and returns its
    /// 0-based index; None with no findings.
    pub fn advance(&mut self, count: usize) -> Option<usize> {
        if count == 0 {
            return None;
        }
        let next = self.position(count).map_or(0, |at| at % count);
        self.shown = Some(next);
        Some(next)
    }

    /// The step button's label: "Show" before the first step, then "Next (k of N)".
    pub fn button_label(&self, count: usize) -> String {
        match self.position(count) {
            Some(k) => format!("Next ({k} of {count})"),
            None => "Show".to_owned(),
        }
    }
}

/// The banner text for `hidden` labels holding hidden characters and `lookalike` labels mixing
/// lookalike scripts; one label may count in both. Empty when both are zero.
pub fn findings_text(hidden: usize, lookalike: usize) -> String {
    let noun = |n: usize| if n == 1 { "label" } else { "labels" };
    let hidden_part = (hidden > 0).then(|| {
        let verb = if hidden == 1 { "holds" } else { "hold" };
        format!(
            "{hidden} {} {verb} hidden characters, shown as <U+...> tags",
            noun(hidden)
        )
    });
    let lookalike_part = (lookalike > 0).then(|| {
        let verb = if lookalike == 1 { "mixes" } else { "mix" };
        format!("{lookalike} {} {verb} lookalike scripts", noun(lookalike))
    });
    match (hidden_part, lookalike_part) {
        (Some(h), Some(l)) => format!("{h}; {l}."),
        (Some(one), None) | (None, Some(one)) => format!("{one}."),
        (None, None) => String::new(),
    }
}

/// The camera that brings `bounds` into a `viewport` shown through `framing`: centred at the
/// current zoom when it fits there, else fitted, but never zoomed in past 1. None while no
/// camera exists yet, since the first frame's fit has not measured the viewport.
pub fn reveal_camera(framing: Framing, viewport: (f64, f64), bounds: Rect) -> Option<Camera> {
    let current = framing.camera()?;
    // The fit zooms in on a small label; it only decides when the label overflows the view.
    let fit = Camera::fit(bounds, viewport);
    let zoom = if fit.zoom >= current.zoom {
        current.zoom
    } else {
        fit.zoom.min(1.0)
    };
    let centre = ((bounds.x0 + bounds.x1) / 2.0, (bounds.y0 + bounds.y1) / 2.0);
    Some(Camera::new(
        (
            centre.0 - viewport.0 / (2.0 * zoom),
            centre.1 - viewport.1 / (2.0 * zoom),
        ),
        zoom,
    ))
}

#[cfg(test)]
mod tests {
    use placemat_core::scene::{Camera, Framing, Rect};

    use super::{Findings, findings_text, reveal_camera};

    #[test]
    fn the_text_counts_hidden_labels_in_the_singular_and_plural() {
        assert_eq!(
            findings_text(1, 0),
            "1 label holds hidden characters, shown as <U+...> tags."
        );
        assert_eq!(
            findings_text(3, 0),
            "3 labels hold hidden characters, shown as <U+...> tags."
        );
    }

    #[test]
    fn the_text_counts_lookalike_labels_in_the_singular_and_plural() {
        assert_eq!(findings_text(0, 1), "1 label mixes lookalike scripts.");
        assert_eq!(findings_text(0, 2), "2 labels mix lookalike scripts.");
    }

    #[test]
    fn the_text_joins_both_kinds_in_every_number() {
        assert_eq!(
            findings_text(1, 1),
            "1 label holds hidden characters, shown as <U+...> tags; \
             1 label mixes lookalike scripts."
        );
        assert_eq!(
            findings_text(2, 1),
            "2 labels hold hidden characters, shown as <U+...> tags; \
             1 label mixes lookalike scripts."
        );
        assert_eq!(
            findings_text(1, 4),
            "1 label holds hidden characters, shown as <U+...> tags; \
             4 labels mix lookalike scripts."
        );
        assert_eq!(
            findings_text(5, 6),
            "5 labels hold hidden characters, shown as <U+...> tags; \
             6 labels mix lookalike scripts."
        );
        assert_eq!(findings_text(0, 0), "");
    }

    #[test]
    fn the_step_button_shows_then_walks_and_wraps() {
        let mut f = Findings::default();
        assert_eq!(f.button_label(2), "Show");
        assert_eq!(f.advance(2), Some(0));
        assert_eq!(f.button_label(2), "Next (1 of 2)");
        assert_eq!(f.advance(2), Some(1));
        assert_eq!(f.button_label(2), "Next (2 of 2)");
        assert_eq!(f.advance(2), Some(0));
        assert_eq!(f.advance(0), None);
    }

    #[test]
    fn the_position_clamps_when_edits_remove_findings() {
        let mut f = Findings::default();
        for _ in 0..3 {
            f.advance(3);
        }
        assert_eq!(f.position(3), Some(3));
        assert_eq!(f.position(2), Some(2));
        assert_eq!(f.button_label(2), "Next (2 of 2)");
        assert_eq!(f.position(0), None);
        // From the clamped last finding, Next wraps to the first.
        assert_eq!(f.advance(2), Some(0));
    }

    #[test]
    fn a_dismissal_holds_until_the_count_rises_above_it() {
        let mut f = Findings::default();
        assert!(!f.visible(0));
        assert!(f.visible(2));
        f.dismiss(2);
        assert!(!f.visible(2));
        assert!(!f.visible(1));
        assert!(f.visible(3));
    }

    const VIEW: (f64, f64) = (800.0, 600.0);

    fn placed(zoom: f64) -> Framing {
        let mut framing = Framing::Unfitted;
        framing.place(Camera::new((0.0, 0.0), zoom));
        framing
    }

    fn centre_on_screen(c: Camera, b: Rect) -> (f64, f64) {
        c.to_screen(((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0))
    }

    #[test]
    fn reveal_waits_for_a_measured_viewport() {
        let b = Rect::new(0.0, 0.0, 10.0, 10.0);
        assert_eq!(reveal_camera(Framing::Unfitted, VIEW, b), None);
    }

    #[test]
    fn reveal_centres_a_fitting_label_at_the_current_zoom() {
        let b = Rect::new(5000.0, 5000.0, 5040.0, 5020.0);
        let c = reveal_camera(placed(2.0), VIEW, b).unwrap();
        assert_eq!(c.zoom, 2.0);
        assert_eq!(centre_on_screen(c, b), (400.0, 300.0));
    }

    #[test]
    fn reveal_fits_an_overflowing_label_but_never_zooms_in_past_one() {
        // At zoom 4 a 400-wide label overflows; the fit would pick about 1.8, capped to 1.
        let b = Rect::new(0.0, 0.0, 400.0, 20.0);
        let c = reveal_camera(placed(4.0), VIEW, b).unwrap();
        assert_eq!(c.zoom, 1.0);
        assert_eq!(centre_on_screen(c, b), (400.0, 300.0));
        // Far out of reach at zoom 1, the fit zooms out as far as it must.
        let huge = Rect::new(0.0, 0.0, 8000.0, 100.0);
        let c = reveal_camera(placed(1.0), VIEW, huge).unwrap();
        assert_eq!(c.zoom, Camera::MIN_ZOOM);
        let (x, y) = centre_on_screen(c, huge);
        assert!(
            (x - 400.0).abs() < 1e-6 && (y - 300.0).abs() < 1e-6,
            "{x}, {y}"
        );
    }
}
