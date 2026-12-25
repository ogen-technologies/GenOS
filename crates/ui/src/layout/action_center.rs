//! Shared geometry for trusted action consent and its revocation list.
use crate::Rect;
pub const PANEL: Rect = Rect::new(16, 142, 448, 556);
pub const CANCEL: Rect = Rect::new(84, 610, 56, 56);
pub const ALLOW: Rect = Rect::new(340, 610, 56, 56);
pub const REMEMBER: Rect = Rect::new(38, 548, 404, 48);
pub const ROW_STEP: i32 = 70;
pub const PARAMETER_STEP: i32 = 66;
pub const fn viewport(review: bool) -> Rect {
    if review {
        Rect::new(38, 270, 404, 266)
    } else {
        Rect::new(38, 220, 404, 364)
    }
}
pub fn row(index: usize, offset: i32) -> Rect {
    Rect::new(
        38,
        220 + index.min(gen_app_contract::actions::GRANT_CAPACITY) as i32 * ROW_STEP - offset,
        404,
        64,
    )
}
