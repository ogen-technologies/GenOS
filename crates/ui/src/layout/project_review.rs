//! One geometry for the trusted review, its content clip and its touch targets.
use crate::Rect;
use gen_desktop::Handedness;
pub struct Layout {
    pub panel: Rect,
    pub title: Rect,
    pub source: Rect,
    pub content: Rect,
    pub refuse: Rect,
    pub allow: Rect,
    pub back: Rect,
}
pub fn layout(hand: Handedness) -> Layout {
    let width = (crate::WIDTH as i32 - 32).min(640);
    let height = (crate::HEIGHT as i32 - super::HEADER_HEIGHT - 40).min(640);
    let panel = Rect::new(
        (crate::WIDTH as i32 - width) / 2,
        super::HEADER_HEIGHT + (crate::HEIGHT as i32 - super::HEADER_HEIGHT - height) / 2,
        width,
        height,
    );
    let header = Rect::new(panel.x + 16, panel.y + 16, panel.w - 32, 48);
    let back = super::navigation::back(header, hand);
    let title = super::navigation::title(header, hand);
    let source = Rect::new(panel.x + 24, panel.y + 72, panel.w - 48, 28);
    let content = Rect::new(
        panel.x + 24,
        panel.y + 114,
        panel.w - 48,
        (panel.h - 210).max(0),
    );
    let w = (panel.w - 64) / 2;
    let left = Rect::new(panel.x + 24, panel.y + panel.h - 72, w, 48);
    let right = Rect::new(panel.x + panel.w - 24 - w, left.y, w, 48);
    let (allow, refuse) = if hand.mirrored() {
        (left, right)
    } else {
        (right, left)
    };
    Layout {
        panel,
        title,
        source,
        content,
        refuse,
        allow,
        back,
    }
}
pub fn content_height(review: &gen_app_contract::project_review::Review, width: i32) -> i32 {
    crate::components::flow_text_height(review.host.as_str(), width, crate::Font::Body)
        + crate::components::flow_text_height(review.operation.as_str(), width, crate::Font::Body)
        + crate::components::flow_text_height(
            review.input_summary.as_str(),
            width,
            crate::Font::Small,
        )
        + 276
}
