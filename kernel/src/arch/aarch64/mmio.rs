//! ARM64 MMIO primitives. Addresses come from a board support package.
pub unsafe fn read32(address: usize) -> u32 {
    // SAFETY: caller supplies an aligned, mapped 32-bit device register.
    unsafe { core::ptr::read_volatile(address as *const u32) }
}
pub unsafe fn write32(address: usize, value: u32) {
    // SAFETY: caller supplies an aligned, mapped 32-bit device register.
    unsafe { core::ptr::write_volatile(address as *mut u32, value) }
}
pub fn barrier() {
    // SAFETY: EL1 barrier has no register or memory-address precondition.
    unsafe {
        core::arch::asm!("dsb sy", options(nostack, preserves_flags));
    }
}
