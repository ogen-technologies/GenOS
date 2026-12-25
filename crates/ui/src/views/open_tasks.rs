//! One live identity strip, morphing into the side rail without scene snapshots.
use super::*;
use crate::launcher_space::morph;

pub(crate) fn draw_layout(
    c: &mut Canvas<'_>,
    ui: &UiState,
    now: u64,
    launcher: crate::launcher_space::LauncherLayout,
    b: crate::Backdrop<'_>,
) {
    let layout = ui.open_task_layout_at(launcher, now);
    let saved = (c.clip(), c.opacity);
    let closing = ui.closing_open_tasks();
    let dragged = ui.dragged_open_task();
    if (layout.count > 0 || closing.is_some()) && layout.surface_alpha() > 0 {
        let fade = if layout.count == 0 {
            closing.map_or(0, |a| 1024 - a.motion.progress(now))
        } else {
            1024
        };
        c.opacity =
            (i32::from(saved.1) * i32::from(layout.surface_alpha()) / 255 * fade / 1024) as u8;
        Material::Overlay.paint(c, layout.surface_bounds(), 28, Some(b), ui.high_contrast);
        c.opacity = saved.1;
    }
    c.clip_content(layout.viewport);
    for p in ui.open_task_placements_for(layout, now) {
        if dragged.is_some_and(|d| d.app == p.app)
            || closing.is_some_and(|a| a.dragged.is_some_and(|d| d.app == p.app))
        {
            continue;
        }
        application_icon(c, ui, p.icon, p.app, false, None);
    }
    c.set_clip(saved.0);
    // The lifted icon is painted above both existing capsules, with no new surface.
    if let Some(p) = dragged {
        application_icon(c, ui, p.icon, p.app, false, None);
    }
    if let Some(a) = closing {
        let progress = a.motion.progress(now);
        let retired_alpha =
            (i32::from(saved.1) * (1024 - progress) * i32::from(layout.surface_alpha())
                / (1024 * 255)) as u8;
        let center = Rect::new(
            a.close.x + a.close.w / 2 - 4,
            a.close.y + a.close.h / 2 - 4,
            8,
            8,
        );
        if let Some(p) = a.dragged.filter(|p| dragged.is_none_or(|d| d.app != p.app)) {
            let icon = if a.cancelled {
                ui.open_task_pose(p.app, layout, now)
                    .map_or(p.icon, |p| p.icon)
            } else if a.motion.spec.animation == crate::navigation::Animation::Slide {
                morph(p.icon, center, progress)
            } else {
                p.icon
            };
            if !a.cancelled {
                c.opacity = retired_alpha;
            }
            application_icon(c, ui, icon, p.app, false, None);
        } else if a.dragged.is_none() {
            // Programmatic batch closure still erases owners immediately; only
            // these public identities survive until the short exit completes.
            for p in a.placements.iter().flatten() {
                c.opacity = retired_alpha;
                application_icon(c, ui, morph(p.icon, center, progress), p.app, false, None);
            }
        }
    }
    c.opacity = saved.1;
}
