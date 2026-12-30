//! Shared UI helpers: the app's asset source (gpui-kit's bundled icons plus the tool icons the
//! bundle lacks), the named kit button and the button on a coloured banner.

use std::borrow::Cow;

use gpui_kit::assets::{Assets, icon_assets};
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::{App, AssetSource, Hsla, SharedString, black, white};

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
pub fn named_button(id: impl Into<SharedString>) -> Button {
    let id = id.into();
    Button::new(id.clone()).accessibility_id(id)
}

/// A banner button's background while hovered and while pressed, for a banner in `bg` with
/// text in `fg`: the banner's own colour moved away from the text's, so the text reads at
/// least as well on it as on the banner.
pub fn banner_tints(bg: Hsla, fg: Hsla) -> (Hsla, Hsla) {
    // The bright banners are already near white, so lightening them takes more to show.
    let (away, hover, active) = if fg.l > bg.l {
        (black(), 0.2, 0.35)
    } else {
        (white(), 0.3, 0.6)
    };
    (
        bg.blend(away.opacity(hover)),
        bg.blend(away.opacity(active)),
    )
}

/// A small button for a banner in `bg` with text in `fg`. The kit's ghost button would put the
/// theme's hover colour, made for the window's background, under the banner's text.
pub fn banner_button(
    id: &'static str,
    label: impl Into<SharedString>,
    bg: Hsla,
    fg: Hsla,
    cx: &App,
) -> Button {
    let (hover, active) = banner_tints(bg, fg);
    named_button(id)
        .custom(
            ButtonCustomVariant::new(cx)
                .foreground(fg)
                .hover(hover)
                .active(active),
        )
        .small()
        .label(label)
}
