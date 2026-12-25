//! Existing private-surface reservation, retained for menu backdrops and erasure.
//! Live task icons do not allocate or build bitmap previews.
use crate::PIXELS;
use gen_graphics::ImageId;
pub(crate) const SLOTS: usize = 6;
pub(crate) const CACHE: usize = gen_hal::display::ACTIVE.private_source_pixels();
const _: () = assert!(CACHE >= PIXELS);
/// Reserved GPU surfaces remain cleared on revocation, including pixels written
/// before a graphics mode change or an interrupted older composition.
pub(crate) const fn image(index: usize) -> ImageId {
    ImageId(9 + index as u16)
}
