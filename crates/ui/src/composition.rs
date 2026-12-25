//! Normalized visual parameters; no timers, hardware or policy mutations here.
use crate::{Modal, Rect};

/// A plain launcher uses its wallpaper. A covered search, window or system
/// page owns content pixels and must be composed before filtering.
pub(crate) fn private_controls(ui: &crate::UiState) -> bool {
    ui.modal == Some(Modal::Controls)
        && (ui.covered_modal().is_some()
            || ui.screen.index().is_none()
            || ui.home_search_visible()
            || ui.has_desktop_windows())
}

/// One classification shared by source stamps and both Canvas adapters. It is
/// a composition policy, never a substitute for private resource authorization.
pub(crate) fn material_backdrop_class(ui: &crate::UiState) -> crate::BackdropClass {
    if ui.session_covered()
        || (!private_controls(ui)
            && matches!(
                ui.modal,
                None | Some(Modal::Controls | Modal::Communication | Modal::Application(_))
            ))
    {
        crate::BackdropClass::Wallpaper
    } else {
        crate::BackdropClass::ComposedContent
    }
}

/// The source excludes the Controls transition itself. Its geometry and pixels
/// remain stable across opening, reversal and a cold cache reconstruction.
pub(crate) fn controls_source_style(ui: &crate::UiState) -> BackdropStyle {
    let source = ui.controls_source_layout();
    let position = match source.space {
        crate::launcher_space::LauncherSpace::Widgets => 1024 - source.progress,
        crate::launcher_space::LauncherSpace::Home => 1024,
        crate::launcher_space::LauncherSpace::Applications => 1024 + source.progress,
    };
    BackdropStyle::page(position).communication(
        if ui.covered_modal() == Some(Modal::Communication) {
            1024
        } else {
            0
        },
    )
}

/// Mix a retained sharp/filtered window pair throughout the complete gesture.
/// CPU uses the existing fused span kernel; GPU samples the same two retained
/// textures. Neither path filters or allocates during the gesture.
pub(crate) fn controls_backdrop(
    c: &mut crate::Canvas<'_>,
    pair: crate::MaterialBackdrop<'_>,
    progress: u32,
) {
    let style = BackdropStyle::default().controls(progress);
    let mix = (u32::from(style.blur) * 255 / 1024) as u8;
    match pair.sharp {
        crate::Backdrop::Pixels(sharp) => c.wallpaper(sharp, pair.filtered, mix, style.alpha()),
        crate::Backdrop::Texture(gen_graphics::ImageId::WALLPAPER)
            if matches!(
                pair.filtered,
                crate::Backdrop::Texture(gen_graphics::ImageId::FROST)
            ) =>
        {
            // The public pair has a fused GPU primitive too. Private composed
            // sources retain their explicit identities in the general path.
            c.wallpaper_texture(mix, style.alpha());
        }
        crate::Backdrop::Texture(_) => {
            c.copy(pair.sharp);
            c.backdrop(pair.filtered, 0, mix);
            c.round_rect(crate::layout::CANVAS, 0, 0, style.alpha());
        }
    }
}

/// Low prepares a public fallback instead of filtering the private page. Both
/// optical endpoints must use that fallback even when roughness is zero.
pub(crate) fn sheet_backdrop<'a>(
    ui: &crate::UiState,
    pair: crate::MaterialBackdrop<'a>,
) -> crate::MaterialBackdrop<'a> {
    // Retain the semantic class after replacing the pixels: legacy callers
    // passing SCENE instead of MODAL must also fall back to this public source.
    let pair = if ui.graphics_mode().minimal_motion() {
        crate::MaterialBackdrop::single(pair.filtered)
    } else {
        pair
    };
    match material_backdrop_class(ui) {
        crate::BackdropClass::Wallpaper => crate::MaterialBackdrop::single(pair.filtered),
        crate::BackdropClass::ComposedContent => {
            crate::MaterialBackdrop::composed(pair.sharp, pair.filtered)
        }
    }
}

/// Dependency of a complete window source on pixels painted before it.
/// Native windows own an opaque neutral Material::Window canvas, independent of
/// wallpaper. System pages paint the same canvas; their navigation and transient
/// panels still retain the underlying source through the ordinary page path.
/// This is compositor-owned metadata, never an application-supplied assertion.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum WindowBase {
    Wallpaper,
    OwnSurface,
}
/// A window loses its shadow continuously before returning to an icon. This
/// does not add a persistent shadow to launcher icons or their glass shells.
pub(crate) fn window_shadow_alpha(bounds: Rect) -> u8 {
    (bounds.w.saturating_sub(96).clamp(0, 208) * 48 / 208) as u8
}

/// One presentation for the native surface, its shadow and its public icon.
/// Derive opacity from absolute geometry, rather than motion elapsed time:
/// release, recapture and cancellation cannot restart either fade.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct WindowPresentation {
    pub bounds: Rect,
    pub radius: i32,
    pub content_alpha: u8,
    pub icon_alpha: u8,
}
impl WindowPresentation {
    pub(crate) fn new(bounds: Rect, radius: i32, icon_width: i32) -> Self {
        let full = crate::layout::tasks::WINDOW.w;
        let icon_width = icon_width.clamp(1, full - 1);
        let width = bounds.w.clamp(icon_width, full);
        let collapse = (full - width) * 1000 / (full - icon_width);
        // A short complementary crossfade avoids an empty handoff. Content
        // remains readable until 65%, is fully absent at 80%, then only the
        // public icon continues to its destination. One curve owns both fades.
        let icon_alpha = (crate::navigation::reveal(collapse, 650, 800) * 255 / 1024) as u8;
        let content_alpha = 255 - icon_alpha;
        Self {
            bounds,
            radius,
            content_alpha,
            icon_alpha,
        }
    }
}
impl WindowBase {
    pub(crate) fn for_modal(modal: Option<Modal>) -> Self {
        if matches!(modal, Some(Modal::Application(_))) {
            Self::OwnSurface
        } else {
            Self::Wallpaper
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct BackdropStyle {
    /// Per mille opacity, capped at 300 on Widgets and 450 in Controls.
    pub darkness: u16,
    /// Mix between prefiltered wallpaper endpoints, 0..1024.
    pub blur: u16,
}
impl BackdropStyle {
    pub fn page(position: i32) -> Self {
        let position = position.clamp(0, 2048);
        Self {
            darkness: ((1024 - position).max(0) * 300 / 1024) as u16,
            blur: (position - 1024).max(0) as u16,
        }
    }
    pub fn controls(self, progress: u32) -> Self {
        let p = progress.min(1024);
        Self {
            darkness: (u32::from(self.darkness) + (450 - u32::from(self.darkness)) * p / 1024)
                as u16,
            blur: (u32::from(self.blur) + (1024 - u32::from(self.blur)) * p / 1024) as u16,
        }
    }
    pub fn communication(self, progress: u32) -> Self {
        let p = progress.min(1024);
        Self {
            darkness: ((u32::from(self.darkness) * (1024 - p) + 180 * p) / 1024) as u16,
            blur: ((u32::from(self.blur) * (1024 - p) + 1024 * p) / 1024) as u16,
        }
    }
    /// `blend` uses 256 steps; floor so the requested opacity is never exceeded.
    pub fn alpha(self) -> u8 {
        (u32::from(self.darkness) * 256 / 1000).saturating_sub(1) as u8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_handoff_crossfades_without_a_gap_and_hides_content_at_80_percent() {
        // A 400-unit reduction makes the requested 80% boundary exact.
        let full = crate::layout::tasks::WINDOW.w;
        let icon = full - 400;
        let mut previous = (255, 0);
        for reduction in 0..=400 {
            let bounds = Rect::new(24, 40, full - reduction, 600);
            let p = WindowPresentation::new(bounds, 28, icon);
            assert_eq!(p.bounds, bounds);
            assert_eq!(p.radius, 28);
            assert!(p.content_alpha <= previous.0);
            assert!(p.icon_alpha >= previous.1);
            assert_eq!(u16::from(p.content_alpha) + u16::from(p.icon_alpha), 255);
            if reduction >= 320 {
                assert_eq!(p.content_alpha, 0);
                assert_eq!(p.icon_alpha, 255);
            }
            if reduction <= 260 {
                assert_eq!(p.icon_alpha, 0);
                assert_eq!(p.content_alpha, 255);
            }
            if (270..=310).contains(&reduction) {
                assert!(p.content_alpha > 0 && p.icon_alpha > 0);
            }
            previous = (p.content_alpha, p.icon_alpha);
        }
        assert_eq!(previous, (0, 255));
        let middle = WindowPresentation::new(Rect::new(0, 0, full - 290, 300), 28, icon);
        assert_eq!((middle.content_alpha, middle.icon_alpha), (128, 127));
        let boundary = WindowPresentation::new(Rect::new(0, 0, full - 320, 300), 28, icon);
        assert_eq!((boundary.content_alpha, boundary.icon_alpha), (0, 255));
    }

    #[test]
    fn window_handoff_is_bounded_for_every_native_icon_size() {
        let full = crate::layout::tasks::WINDOW.w;
        for origin in [32, 48, 52, 56, 64, 80, 216] {
            let start = WindowPresentation::new(crate::layout::tasks::WINDOW, 0, origin);
            assert_eq!((start.content_alpha, start.icon_alpha), (255, 0));
            let end =
                WindowPresentation::new(Rect::new(16, 400, origin, origin), origin / 2, origin);
            assert_eq!((end.content_alpha, end.icon_alpha), (0, 255));
            for width in origin..=full {
                let bounds = Rect::new(16, 400, width, width);
                let forward = WindowPresentation::new(bounds, 28, origin);
                assert_eq!(
                    u16::from(forward.content_alpha) + u16::from(forward.icon_alpha),
                    255
                );
                if (full - width) * 1000 >= (full - origin) * 800 {
                    assert_eq!(forward.content_alpha, 0);
                    assert_eq!(forward.icon_alpha, 255);
                }
            }
        }
    }
}
