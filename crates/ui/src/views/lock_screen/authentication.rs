//! Anonymous nine-point feedback. The submitted path is already erased.
use super::*;
use crate::{AuthenticationFeedback, AuthenticationStatus, components::orbit};

pub(super) fn draw(
    c: &mut Canvas<'_>,
    ui: &UiState,
    l: layout::lock_screen::LockLayout,
    feedback: AuthenticationFeedback,
) {
    let p = feedback.collapse;
    let opacity = c.opacity;
    let center = (
        240 + l.tool_offset_x,
        layout::setup::PATTERN.y + layout::setup::PATTERN.h / 2 + l.tool_offset_y,
    );
    let result = feedback.status != AuthenticationStatus::Checking;
    let color = if feedback.status == AuthenticationStatus::Rejected {
        AMBER
    } else {
        MINT
    };
    let clip = c.clip();
    c.clip_content(l.tool_clip);
    c.opacity = (u32::from(opacity) * (1024 - p) as u32 / 1024) as u8;
    c.centered(
        Rect::new(
            32 + l.tool_offset_x,
            layout::setup::PATTERN_CAPTION.y + l.tool_offset_y,
            416,
            30,
        ),
        ui.language()
            .choose("Reliez au moins 6 points", "Connect at least 6 dots"),
        Font::Caption,
        SECONDARY,
    );
    c.opacity = opacity;
    // All nine canonical nodes move together. No selection, order or count
    // from the user's credential is retained for this animation.
    for node in 0..9 {
        let (x, y) = layout::setup::pattern_node(node);
        let target = orbit::point(center, 44, i32::from(node) * 100 / 9 + feedback.orbit);
        let alpha = if feedback.status == AuthenticationStatus::Accepted {
            180 - feedback.result * 80 / 1024
        } else {
            180
        };
        let tint = if feedback.status == AuthenticationStatus::Rejected {
            crate::raster::blend(AMBER, INK, (feedback.result * 255 / 1024) as u8)
        } else {
            crate::raster::blend(INK, color, (p * 255 / 1024) as u8)
        };
        c.circle(
            crate::launcher_space::mix(x + l.tool_offset_x, target.0, p),
            crate::launcher_space::mix(y + l.tool_offset_y, target.1, p),
            5 - 2 * p / 1024,
            tint,
            alpha as u8,
        );
    }
    c.opacity = (u32::from(opacity) * p as u32 / 1024) as u8;
    orbit::arc(
        c,
        (center.0, center.1, 44),
        0..100,
        INK,
        if ui.high_contrast { 130 } else { 32 },
    );
    if !result {
        orbit::arc(
            c,
            (center.0, center.1, 44),
            feedback.orbit..feedback.orbit + 18,
            color,
            200,
        );
    } else {
        orbit::arc(
            c,
            (center.0, center.1, 44),
            0..(feedback.result * 100 / 1024),
            color,
            180,
        );
    }
    let symbol = if !result {
        Icon::Lock
    } else if feedback.status == AuthenticationStatus::Accepted {
        Icon::Check
    } else {
        Icon::Close
    };
    if result {
        // The result replaces the lock with a short crossfade in the same bounds.
        c.opacity =
            (u32::from(opacity) * p as u32 * (1024 - feedback.result) as u32 / (1024 * 1024)) as u8;
        icons::draw(c, Icon::Lock, center.0 - 17, center.1 - 17, 34, INK);
        c.opacity = (u32::from(opacity) * p as u32 * feedback.result as u32 / (1024 * 1024)) as u8;
    }
    icons::draw(
        c,
        symbol,
        center.0 - 17,
        center.1 - 17,
        34,
        if result { color } else { INK },
    );
    c.opacity = opacity;
    c.set_clip(clip);
}
