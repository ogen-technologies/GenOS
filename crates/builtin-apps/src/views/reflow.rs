//! Built-in design anchors, resolved once per service response. Text, icons and
//! touch sizes remain native; rows, fields and surfaces absorb the viewport.
//! The document uses a bounded scroll window, not a resized 480px bitmap.
use super::*;

pub(crate) fn apply(
    kind: Kind,
    scene: &mut AppScene,
    viewport: ViewportMetrics,
    offset: u32,
) -> Result<(), AppError> {
    viewport.validate()?;
    if viewport.width < 320 {
        return Err(AppError::Unsupported);
    }
    let width = i32::from(viewport.width);
    let document_height = u32::from(viewport.height.max(VIEWPORT_HEIGHT));
    let extra_height = document_height - u32::from(VIEWPORT_HEIGHT);
    for node in scene.nodes.iter_mut().flatten() {
        let (x, w) = (i32::from(node.x), i32::from(node.width));
        let right = i32::from(VIEWPORT_WIDTH) - x - w;
        let (x, w) = if kind == Kind::Phone && (10..=21).contains(&node.id) {
            ((width - 288) / 2 + i32::from((node.id - 10) % 3) * 108, w)
        } else if kind == Kind::Phone && node.id == 24 {
            (32, w)
        } else if kind == Kind::Phone && node.id == 22 {
            (width - 80, w)
        } else if w >= 240 {
            (x, width - x - right)
        } else if 2 * x + w == i32::from(VIEWPORT_WIDTH) {
            ((width - w) / 2, w)
        } else if x >= 300 {
            (width - right - w, w)
        } else {
            (x, w)
        };
        node.x = u16::try_from(x).map_err(|_| AppError::Invalid)?;
        node.width = u16::try_from(w).map_err(|_| AppError::Invalid)?;
        if node.bottom_anchored() {
            node.y =
                u16::try_from(u32::from(node.y) + extra_height).map_err(|_| AppError::Invalid)?;
        }
        if node.stretches() {
            node.height = u16::try_from(u32::from(node.height) + extra_height)
                .map_err(|_| AppError::Invalid)?;
        }
    }
    scene.viewport = Some(viewport);
    scene.scroll = Some(ScrollWindow {
        offset: offset.min(document_height - u32::from(viewport.height)),
        content_height: document_height,
        window_start: 0,
    });
    scene.validate()
}
