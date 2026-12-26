//! The colours of a button on a coloured banner, in the shipped themes.

use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode};
use gpui_kit::{Hsla, TestAppContext};
use placemat_app::{theme, ui::banner_tints};

/// The WCAG 2 contrast ratio between two opaque colours.
fn contrast(a: Hsla, b: Hsla) -> f32 {
    let lum = |c: Hsla| {
        let c = c.to_rgb();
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

#[gpui_kit::test]
fn text_reads_on_every_banner_button_in_every_state(cx: &mut TestAppContext) {
    cx.update(|cx| {
        theme::init_kit(cx);
        theme::install(cx);
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            Theme::change(mode, None, cx);
            let t = cx.theme();
            for (name, bg, fg) in [
                ("info", t.info, t.info_foreground),
                ("warning", t.warning, t.warning_foreground),
                ("danger", t.danger, t.danger_foreground),
            ] {
                let (hover, active) = banner_tints(bg, fg);
                for (state, ground) in [("idle", bg), ("hovered", hover), ("pressed", active)] {
                    let ratio = contrast(ground, fg);
                    assert!(ratio >= 4.5, "{mode:?} {name} {state}: {ratio:.2}:1");
                }
                // Each state differs enough from the one before to be seen.
                for (state, from, to) in [("hover", bg, hover), ("press", hover, active)] {
                    let step = contrast(from, to);
                    assert!(step >= 1.1, "{mode:?} {name} {state} step: {step:.2}:1");
                }
            }
        }
    });
}
