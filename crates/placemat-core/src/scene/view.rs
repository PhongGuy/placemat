//! The camera that maps world units to screen pixels, and the pure rules a renderer applies at
//! a given zoom: how much detail an element gets, which label size to draw, and the dash pattern.

use super::Rect;
use crate::board::Dash;

/// The view onto the board: `screen = (world - origin) * zoom`.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    /// The world point at the screen's top-left corner.
    pub origin: (f64, f64),
    /// Screen pixels per world unit, within [`Camera::MIN_ZOOM`, `Camera::MAX_ZOOM`].
    pub zoom: f64,
}

impl Camera {
    /// The farthest a camera zooms out.
    pub const MIN_ZOOM: f64 = 0.1;
    /// The farthest a camera zooms in.
    pub const MAX_ZOOM: f64 = 30.0;
    /// The clear border [`Camera::fit`] leaves around the content, in logical pixels (the
    /// window's own units, never scaled by the display's scale factor).
    pub const FIT_MARGIN: f64 = 32.0;
    /// The largest origin coordinate a pan or zoom may reach; one that would go past it, or
    /// overflow, is refused, so the origin stays finite for any finite input.
    pub const ORIGIN_MAX: f64 = 1e12;

    /// A camera at `origin` with `zoom` clamped to the allowed range; a non-finite zoom is 1.
    pub fn new(origin: (f64, f64), zoom: f64) -> Self {
        Self {
            origin,
            zoom: clamp_zoom(zoom),
        }
    }

    /// The screen position of a world point.
    pub fn to_screen(self, world: (f64, f64)) -> (f64, f64) {
        (
            (world.0 - self.origin.0) * self.zoom,
            (world.1 - self.origin.1) * self.zoom,
        )
    }

    /// The world point under a screen position.
    pub fn to_world(self, screen: (f64, f64)) -> (f64, f64) {
        (
            screen.0 / self.zoom + self.origin.0,
            screen.1 / self.zoom + self.origin.1,
        )
    }

    /// Moves the content by a screen-space drag. A non-finite delta, or one that would put the
    /// origin past [`Camera::ORIGIN_MAX`], is ignored.
    pub fn pan(&mut self, screen_dx: f64, screen_dy: f64) {
        if !(screen_dx.is_finite() && screen_dy.is_finite()) {
            return;
        }
        let origin = (
            self.origin.0 - screen_dx / self.zoom,
            self.origin.1 - screen_dy / self.zoom,
        );
        self.commit(origin, self.zoom);
    }

    /// Scales the zoom by `factor`, clamped, keeping the world point under `screen` fixed.
    /// A factor that is not finite and positive, a non-finite `screen`, or a zoom that would
    /// put the origin past [`Camera::ORIGIN_MAX`] is ignored, leaving zoom and origin unchanged.
    pub fn zoom_about(&mut self, screen: (f64, f64), factor: f64) {
        if !(factor.is_finite() && factor > 0.0 && screen.0.is_finite() && screen.1.is_finite()) {
            return;
        }
        let world = self.to_world(screen);
        let zoom = clamp_zoom(self.zoom * factor);
        let origin = (world.0 - screen.0 / zoom, world.1 - screen.1 / zoom);
        self.commit(origin, zoom);
    }

    // Refuse rather than clamp: clamping the origin would break the cursor-fixed zoom, and a
    // move that far out has no meaning on a board anyway. NaN fails the bound check too.
    fn commit(&mut self, origin: (f64, f64), zoom: f64) {
        let within = |v: f64| v.abs() <= Self::ORIGIN_MAX;
        if within(origin.0) && within(origin.1) {
            self.origin = origin;
            self.zoom = zoom;
        }
    }

    /// The world rectangle a viewport of the given pixel size shows.
    pub fn view(self, viewport: (f64, f64)) -> Rect {
        let far = self.to_world(viewport);
        Rect::new(self.origin.0, self.origin.1, far.0, far.1)
    }

    /// The camera that shows all of `content` centred in `viewport` with [`Camera::FIT_MARGIN`]
    /// logical pixels clear on each side, shrunk to a quarter of the shorter viewport side when
    /// the viewport is small. Zoom is the smallest inner-to-content ratio over non-zero sides (1
    /// for a point), clamped. A viewport side that is not finite and positive gives zoom 1
    /// centred on the content.
    pub fn fit(content: Rect, viewport: (f64, f64)) -> Camera {
        let centre = (
            (content.x0 + content.x1) / 2.0,
            (content.y0 + content.y1) / 2.0,
        );
        let usable = |side: f64| side.is_finite() && side > 0.0;
        if !(usable(viewport.0) && usable(viewport.1)) {
            return Camera {
                origin: centre,
                zoom: 1.0,
            };
        }
        // The margin is in screen pixels, so it narrows the viewport before the ratio is taken;
        // centring against the full viewport then also holds when the zoom is clamped.
        let margin = Self::FIT_MARGIN.min(viewport.0.min(viewport.1) / 4.0);
        let ratios = [
            (viewport.0 - 2.0 * margin, content.width()),
            (viewport.1 - 2.0 * margin, content.height()),
        ];
        let zoom = ratios
            .iter()
            .filter(|(_, side)| *side > 0.0)
            .map(|(inner, side)| inner / side)
            .reduce(f64::min)
            .unwrap_or(1.0);
        let zoom = clamp_zoom(zoom);
        Camera {
            origin: (
                centre.0 - viewport.0 / (2.0 * zoom),
                centre.1 - viewport.1 / (2.0 * zoom),
            ),
            zoom,
        }
    }
}

impl Default for Camera {
    fn default() -> Self {
        Self::new((0.0, 0.0), 1.0)
    }
}

/// Who owns the camera: the fit, which follows the viewport until the user moves the view, or
/// the user, whose camera stays put through any resize.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Framing {
    /// No camera yet; the next frame fits the content.
    #[default]
    Unfitted,
    /// The fit for `viewport`, refitted when the viewport size changes.
    Fitted {
        /// The viewport size the camera was fitted to.
        viewport: (f64, f64),
        /// The fitted camera.
        camera: Camera,
    },
    /// A camera the user placed by panning or zooming.
    Placed(Camera),
}

impl Framing {
    /// The camera for this frame: fits when Unfitted, or when Fitted and the viewport changed.
    /// No content gives the default camera, still recorded as the fit for `viewport`.
    pub fn camera_for(&mut self, content: Option<Rect>, viewport: (f64, f64)) -> Camera {
        match *self {
            Self::Placed(camera) => camera,
            Self::Fitted {
                viewport: fitted,
                camera,
            } if fitted == viewport => camera,
            Self::Unfitted | Self::Fitted { .. } => {
                let camera = content.map_or_else(Camera::default, |c| Camera::fit(c, viewport));
                *self = Self::Fitted { viewport, camera };
                camera
            }
        }
    }

    /// The user's camera change; an equal camera leaves the framing as it was, so a zoom
    /// clamped at its limit or a zero drag step does not stop the fit following the viewport.
    pub fn place(&mut self, camera: Camera) {
        if self.camera() != Some(camera) {
            *self = Self::Placed(camera);
        }
    }

    /// Hands a fitted camera to the user, so it stays put through a resize, and returns the
    /// fit it replaced. Unfitted, Placed, and a fit to a viewport with no area are left as
    /// they were and give None; that last one must still give way to a real fit.
    pub fn pin(&mut self) -> Option<Framing> {
        let fitted = *self;
        match fitted {
            Self::Fitted { viewport, camera } if viewport.0 > 0.0 && viewport.1 > 0.0 => {
                *self = Self::Placed(camera);
                Some(fitted)
            }
            Self::Unfitted | Self::Fitted { .. } | Self::Placed(_) => None,
        }
    }

    /// The current camera, None while Unfitted.
    pub fn camera(&self) -> Option<Camera> {
        match *self {
            Self::Unfitted => None,
            Self::Fitted { camera, .. } | Self::Placed(camera) => Some(camera),
        }
    }
}

fn clamp_zoom(zoom: f64) -> f64 {
    if zoom.is_finite() {
        zoom.clamp(Camera::MIN_ZOOM, Camera::MAX_ZOOM)
    } else {
        1.0
    }
}

/// How much of an element to draw, by its on-screen extent.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Detail {
    /// The full hand-drawn geometry and label.
    Full,
    /// A plain outline.
    Simple,
    /// A single dot.
    Dot,
}

/// Elements smaller than this many pixels draw as a dot.
pub const DOT_BELOW_PX: f32 = 2.0;
/// Elements smaller than this many pixels draw as a plain outline.
pub const SIMPLE_BELOW_PX: f32 = 24.0;

/// The detail level for an element whose largest on-screen side is `px_extent`; NaN is a dot.
pub fn detail(px_extent: f32) -> Detail {
    if px_extent.is_nan() || px_extent < DOT_BELOW_PX {
        Detail::Dot
    } else if px_extent < SIMPLE_BELOW_PX {
        Detail::Simple
    } else {
        Detail::Full
    }
}

/// Labels smaller than this many pixels are not drawn.
pub const LABEL_MIN_PX: f32 = 4.0;
/// The largest label size drawn, in pixels.
pub const LABEL_MAX_PX: f32 = 256.0;

/// The exact pixel size of a label of `world_size` at `zoom`, clamped to [`LABEL_MAX_PX`], or
/// `None` when it would be under [`LABEL_MIN_PX`] or is NaN. [`glyph_px`] picks the raster size.
pub fn label_px(world_size: f32, zoom: f64) -> Option<f32> {
    let px = (f64::from(world_size) * zoom) as f32;
    if px.is_nan() || px < LABEL_MIN_PX {
        return None;
    }
    Some(px.min(LABEL_MAX_PX))
}

/// Settled labels raster at whole device pixels up to this size; larger ones keep the moving
/// step, so the glyph atlas holds a bounded set of sizes either way.
const SETTLED_MAX_DEVICE_PX: f32 = 64.0;

/// The size to raster a label of exact size `px` at, never above `px`. Moving: the
/// eighth-octave step at or below `px`. Settled: `px` floored to a whole device pixel while
/// `px * scale_factor <= 64`, the moving size above.
pub fn glyph_px(px: f32, scale_factor: f32, settled: bool) -> f32 {
    let device = px * scale_factor;
    // Each min guards a rounding that lands a hair above `px`: the division back from device
    // pixels at a fractional scale, and a log that rounds up just under a step.
    if settled && device <= SETTLED_MAX_DEVICE_PX {
        return (device.floor() / scale_factor).min(px);
    }
    ((8.0 * px.log2()).floor() / 8.0).exp2().min(px)
}

/// The most dash periods a path is drawn with before it falls back to solid.
pub const DASHES_MAX: f32 = 2000.0;

/// The `[on, off]` dash pattern in pixels for a stroke `width_px` wide along a path `path_px`
/// long, scaled from Excalidraw's patterns. `None` means draw solid: a solid dash, a non-finite
/// input, a pattern whose lengths or period overflow, or a path that would need more than
/// [`DASHES_MAX`] periods.
pub fn dash_array(dash: Dash, width_px: f32, path_px: f32) -> Option<[f32; 2]> {
    if !(width_px.is_finite() && path_px.is_finite()) {
        return None;
    }
    let w = width_px.max(1.0);
    let pattern = match dash {
        Dash::Solid => return None,
        Dash::Dashed => [4.0 * w, 5.0 * w],
        Dash::Dotted => [0.75 * w, 4.0 * w],
    };
    let [on, off] = pattern;
    if !(on.is_finite() && off.is_finite() && (on + off).is_finite()) {
        return None;
    }
    (path_px / (on + off) <= DASHES_MAX).then_some(pattern)
}

#[cfg(test)]
mod framing_tests {
    use super::{Camera, Framing};
    use crate::scene::Rect;

    const BOARD: Rect = Rect {
        x0: 0.0,
        y0: 0.0,
        x1: 400.0,
        y1: 200.0,
    };

    #[test]
    fn the_first_call_fits_the_content() {
        let mut framing = Framing::default();
        let camera = framing.camera_for(Some(BOARD), (1494.0, 1019.0));
        assert_eq!(camera, Camera::fit(BOARD, (1494.0, 1019.0)));
        assert_eq!(framing.camera(), Some(camera));
    }

    #[test]
    fn the_same_viewport_keeps_the_camera() {
        let mut framing = Framing::default();
        let first = framing.camera_for(Some(BOARD), (800.0, 600.0));
        let moved = Rect::new(-50.0, -50.0, 900.0, 900.0);
        assert_eq!(framing.camera_for(Some(moved), (800.0, 600.0)), first);
    }

    #[test]
    fn a_new_viewport_refits_while_fitted() {
        let mut framing = Framing::default();
        framing.camera_for(Some(BOARD), (1494.0, 1019.0));
        let camera = framing.camera_for(Some(BOARD), (1278.0, 764.0));
        assert_eq!(camera, Camera::fit(BOARD, (1278.0, 764.0)));
    }

    // A window can lay out a zero-width or zero-height canvas before it settles; that
    // degenerate fit must give way to a real fit once a usable size arrives.
    fn refit_after(degenerate: [(f64, f64); 2]) {
        let mut framing = Framing::default();
        for viewport in degenerate {
            framing.camera_for(Some(BOARD), viewport);
        }
        let camera = framing.camera_for(Some(BOARD), (1280.0, 800.0));
        assert_eq!(camera, Camera::fit(BOARD, (1280.0, 800.0)));
        assert_ne!(camera, Camera::fit(BOARD, (0.0, 0.0)));
    }

    #[test]
    fn a_real_size_refits_after_zero_width_then_zero_height() {
        refit_after([(0.0, 800.0), (1280.0, 0.0)]);
    }

    #[test]
    fn a_real_size_refits_after_zero_height_then_zero_width() {
        refit_after([(1280.0, 0.0), (0.0, 800.0)]);
    }

    #[test]
    fn a_placed_camera_survives_a_resize() {
        let mut framing = Framing::default();
        framing.camera_for(Some(BOARD), (800.0, 600.0));
        let placed = Camera::new((10.0, 20.0), 2.0);
        framing.place(placed);
        assert_eq!(framing.camera_for(Some(BOARD), (1200.0, 900.0)), placed);
    }

    #[test]
    fn placing_an_equal_camera_stays_fitted() {
        let mut framing = Framing::default();
        let fitted = framing.camera_for(Some(BOARD), (800.0, 600.0));
        framing.place(fitted);
        let camera = framing.camera_for(Some(BOARD), (1200.0, 900.0));
        assert_eq!(camera, Camera::fit(BOARD, (1200.0, 900.0)));
    }

    #[test]
    fn a_pinned_fit_keeps_its_camera_across_a_new_viewport() {
        let mut framing = Framing::default();
        let fitted = framing.camera_for(Some(BOARD), (800.0, 600.0));
        let before = framing;
        assert_eq!(framing.pin(), Some(before));
        assert_eq!(framing, Framing::Placed(fitted));
        assert_eq!(framing.camera_for(Some(BOARD), (1200.0, 900.0)), fitted);
    }

    #[test]
    fn pinning_an_unfitted_framing_does_nothing() {
        let mut framing = Framing::Unfitted;
        assert_eq!(framing.pin(), None);
        assert_eq!(framing, Framing::Unfitted);
    }

    #[test]
    fn pinning_a_placed_camera_does_nothing() {
        let mut framing = Framing::Placed(Camera::new((10.0, 20.0), 2.0));
        let before = framing;
        assert_eq!(framing.pin(), None);
        assert_eq!(framing, before);
    }

    // Pinning the degenerate fit of an unsettled canvas would freeze a camera no real window
    // ever showed.
    #[test]
    fn pinning_a_zero_area_fit_does_nothing_and_a_real_size_still_fits() {
        for degenerate in [(0.0, 800.0), (1280.0, 0.0)] {
            let mut framing = Framing::default();
            framing.camera_for(Some(BOARD), degenerate);
            let before = framing;
            assert_eq!(framing.pin(), None);
            assert_eq!(framing, before);
            let camera = framing.camera_for(Some(BOARD), (1280.0, 800.0));
            assert_eq!(camera, Camera::fit(BOARD, (1280.0, 800.0)));
        }
    }

    #[test]
    fn unfitted_after_fitted_refits_on_the_next_call() {
        let mut framing = Framing::default();
        framing.camera_for(Some(BOARD), (800.0, 600.0));
        framing.place(Camera::new((10.0, 20.0), 2.0));
        framing = Framing::Unfitted;
        assert_eq!(framing.camera(), None);
        let camera = framing.camera_for(Some(BOARD), (800.0, 600.0));
        assert_eq!(camera, Camera::fit(BOARD, (800.0, 600.0)));
    }

    #[test]
    fn no_content_gives_the_default_camera_and_still_follows_the_viewport() {
        let mut framing = Framing::default();
        assert_eq!(framing.camera_for(None, (800.0, 600.0)), Camera::default());
        assert!(matches!(
            framing,
            Framing::Fitted {
                viewport: (800.0, 600.0),
                ..
            }
        ));
        assert_eq!(
            framing.camera_for(Some(BOARD), (1200.0, 900.0)),
            Camera::fit(BOARD, (1200.0, 900.0))
        );
    }
}
