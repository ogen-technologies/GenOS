//! Read-only RTC observation. No RTC time is used for permission deadlines.
use crate::arch::aarch64::mmio::read32;
pub struct Pl031<const BASE: usize>;
impl<const BASE: usize> Pl031<BASE> {
    /// # Safety
    /// Platform has mapped this PL031 register window before the call.
    pub unsafe fn unix_seconds() -> Option<u64> {
        // SAFETY: caller supplies the mapped, aligned platform-owned registers.
        unsafe {
            if read32(BASE + 0xfe0) & 255 != 0x31 {
                None
            } else {
                Some(u64::from(read32(BASE)))
            }
        }
    }
}
