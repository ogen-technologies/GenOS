//! Two bounded page presentations, with fixed system chrome and no modal sheet.
use super::*;
pub(crate) fn navigation_pages(
    c: &mut Canvas<'_>,
    ui: &UiState,
    shell: &Shell,
    now: u64,
    frost: crate::Backdrop<'_>,
    cached: bool,
) -> bool {
    let Some(motion) = ui.navigation_motion(now) else {
        return false;
    };
    if motion.from.screen.index().is_none() && motion.to.screen.index().is_none() {
        // Keep the fixed header and crossfade gaps on the system-page canvas.
        Material::Window.paint(c, layout::CANVAS, 0, None, ui.high_contrast);
    }
    let style = motion.style(now).with_handedness(ui.handedness());
    let (clip, x, y, alpha) = (c.clip(), c.offset_x, c.offset_y, c.opacity);
    for (index, (route, layer)) in [(motion.from, style.from), (motion.to, style.to)]
        .into_iter()
        .enumerate()
    {
        if layer.clip.w == 0 || layer.alpha == 0 {
            continue;
        }
        c.set_clip(clip.intersection(layer.clip));
        c.offset_x = layer.x;
        c.offset_y = 0;
        c.opacity = (u16::from(alpha) * u16::from(layer.alpha) / 255) as u8;
        if cached {
            c.layer(layout::CANVAS, gen_graphics::ImageId(9 + index as u16));
        } else {
            page_at(c, route, ui, shell, now, frost);
        }
    }
    c.offset_x = 0;
    c.offset_y = 0;
    c.opacity = alpha;
    if let Some(edge) = style.edge {
        c.set_clip(clip.intersection(Rect::new(
            0,
            layout::HEADER_HEIGHT,
            crate::WIDTH as i32,
            crate::HEIGHT as i32 - layout::HEADER_HEIGHT,
        )));
        // A short, bounded edge shadow gives depth without a blur pass.
        for i in 0..8 {
            c.round_rect(
                Rect::new(
                    if ui.handedness().mirrored() {
                        edge + 7 - i
                    } else {
                        edge - 8 + i
                    },
                    layout::HEADER_HEIGHT,
                    1,
                    crate::HEIGHT as i32 - layout::HEADER_HEIGHT,
                ),
                0,
                0,
                (i * 4) as u8,
            );
        }
    }
    c.set_clip(clip);
    c.offset_x = x;
    c.offset_y = y;
    c.opacity = alpha;
    true
}
