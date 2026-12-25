//! Native Device Lab overlay. Rendered by the display owner, independently of
//! app input. No uncalibrated contact can activate the underlying OS.
use super::input::Overlay;
use gen_ui::{Canvas, Font, Rect};

pub fn render(pixels: &mut [u32], source: &[u32], overlay: Overlay) {
    // A small cross filter gives a low blur on a dimmed neutral backdrop. No
    // scratch allocation, radius-dependent loop or full-resolution blur chain.
    for y in 0..1280usize {
        let above = y.saturating_sub(4);
        let below = (y + 4).min(1279);
        for x in 0..800usize {
            let left = x.saturating_sub(4);
            let right = (x + 4).min(799);
            let indices = [
                y * 800 + x,
                above * 800 + x,
                below * 800 + x,
                y * 800 + left,
                y * 800 + right,
            ];
            let channel = |shift: u32| {
                indices
                    .iter()
                    .map(|&i| (source[i] >> shift) & 255u32)
                    .sum::<u32>()
                    / 20
            };
            pixels[y * 800 + x] = 0xff000000 | (channel(16) << 16) | (channel(8) << 8) | channel(0);
        }
    }
    let Some(mut canvas) = Canvas::new(pixels, 800, 1280) else {
        return;
    };
    let top = if overlay.view.index == 4 { 300 } else { 460 };
    canvas.round_rect(Rect::new(130, top, 540, 250), 28, 0xffffff, 18);
    canvas.text(278, top + 30, "OGEN Device Lab", Font::Title, 0xe5eeed);
    let title = if overlay.failed {
        "Tactile indisponible"
    } else if !overlay.available {
        "Préparation du tactile"
    } else {
        "Calibrage de l’écran"
    };
    canvas.text(238, top + 76, title, Font::Heading, 0xffffff);
    let message = if overlay.failed {
        "Le diagnostic sera relevé au retour USB"
    } else if overlay.view.retries > 0 {
        "Reprends les cinq points, un doigt à la fois"
    } else {
        "Maintiens le point, puis relâche"
    };
    canvas.text(204, top + 132, message, Font::Body, 0xb9c5c3);
    for i in 0..5 {
        canvas.circle(
            360 + i * 20,
            top + 199,
            4,
            if (i as usize) < overlay.view.index {
                0xa0ead8
            } else {
                0x77827f
            },
            210,
        );
    }
    if overlay.available
        && !overlay.failed
        && let Some(p) = overlay.target
    {
        let (x, y) = (i32::from(p.x), i32::from(p.y));
        canvas.circle(x, y, 40, 0xffffff, 45);
        canvas.circle(x, y, 35, 0x111a1c, 230);
        canvas.circle(x, y, 26, 0xb0f6e4, 70 + overlay.view.progress / 2);
        canvas.circle(x, y, 9, 0xf0fff9, 255);
        canvas.line(x - 47, y, x - 40, y, 0xffffff, 130);
        canvas.line(x + 40, y, x + 47, y, 0xffffff, 130);
        canvas.line(x, y - 47, x, y - 40, 0xffffff, 130);
        canvas.line(x, y + 40, x, y + 47, 0xffffff, 130);
    }
}
