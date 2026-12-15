//! Shared UI helpers: the app's asset source (gpui-kit's bundled icons plus the tool icons the
//! bundle lacks) and the named kit button.

use std::borrow::Cow;

use gpui_kit::assets::{Assets, icon_assets};
use gpui_kit::component::button::Button;
use gpui_kit::{AssetSource, SharedString};

// The toolbar's icons that the kit's default bundle leaves out; square and minus are in it.
icon_assets!(
    ToolIcons,
    [MousePointer2, Diamond, Circle, MoveUpRight, Type, Pencil]
);

/// The assets the app draws with. A path neither source has is absent rather than an error,
/// so GPUI falls back instead of failing the frame.
pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<Cow<'static, [u8]>>> {
        if let Some(icon) = ToolIcons.load(path)? {
            return Ok(Some(icon));
        }
        Ok(Assets.load(path).ok().flatten())
    }

    fn list(&self, path: &str) -> gpui_kit::Result<Vec<SharedString>> {
        let mut all = ToolIcons.list(path)?;
        all.extend(Assets.list(path)?);
        Ok(all)
    }
}

/// A kit button whose session (accessibility) id equals its element id `id`, so session and
/// headless trees name it alike.
#[allow(clippy::disallowed_methods)]
pub fn named_button(id: &'static str) -> Button {
    Button::new(id).accessibility_id(id)
}
