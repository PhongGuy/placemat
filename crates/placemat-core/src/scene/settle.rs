//! Whether the camera is still moving, decided from when it last changed. Labels raster at a
//! coarse step while the canvas moves and at whole pixels once it has rested for [`SETTLE`].

use std::time::{Duration, Instant};

/// How long the camera must rest before labels repaint at their settled raster size.
pub const SETTLE: Duration = Duration::from_millis(150);

/// When the camera last changed, which decides whether the canvas counts as moving.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Settle {
    last: Option<Instant>,
}

impl Settle {
    /// Records a camera change at `now`.
    pub fn camera_changed(&mut self, now: Instant) {
        self.last = Some(now);
    }

    /// Whether the last change was less than [`SETTLE`] before `now`; false before any change.
    pub fn is_moving(self, now: Instant) -> bool {
        self.due(now).is_some()
    }

    /// How long from `now` until the canvas settles, or `None` when it is not moving.
    pub fn due(self, now: Instant) -> Option<Duration> {
        // Measured as time elapsed rather than a deadline, so no Instant arithmetic can overflow.
        let elapsed = now.saturating_duration_since(self.last?);
        SETTLE.checked_sub(elapsed).filter(|rest| !rest.is_zero())
    }
}
