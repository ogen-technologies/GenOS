//! Replaying one declarative tree selects one 32-node window, without allocation.
use gen_app_contract::{
    AppError,
    scene::{AppScene, ViewportMetrics, segmented::SEGMENT_CAPACITY},
};
/// Compose the same tree for every index. Implicit identities use global tree
/// indices; independent segments never duplicate the first segment's identities.
pub fn view<'a>(
    scene: &'a mut AppScene,
    title: &str,
    viewport: ViewportMetrics,
    index: u8,
) -> Result<crate::View<'a>, AppError> {
    if usize::from(index) >= SEGMENT_CAPACITY {
        return Err(AppError::Invalid);
    }
    let mut view = crate::View::responsive(scene, title, viewport);
    view.segment = Some(index);
    Ok(view)
}
