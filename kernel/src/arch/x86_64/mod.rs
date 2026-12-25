//! CPU0-only x86-64 supervisor. Device configuration remains in its BSP.
#[cfg(feature = "pc-rdseed")]
pub mod entropy;
#[cfg(feature = "native-inference")]
pub mod fp;
pub mod framebuffer;
pub mod interrupts;
pub mod memory;
pub mod mmio;
mod pixel_context;
pub mod scaler;
pub mod timer;
pub fn disable_interrupts() -> u64 {
    let flags;
    unsafe {
        core::arch::asm!("pushfq","pop {}","cli",out(reg)flags,options(preserves_flags));
    }
    flags
}
pub fn restore_interrupts(flags: u64) {
    if flags & (1 << 9) != 0 {
        enable_interrupts()
    } else {
        unsafe {
            core::arch::asm!("cli", options(nostack));
        }
    }
}
pub fn enable_interrupts() {
    unsafe {
        core::arch::asm!("sti", options(nostack));
    }
}
pub fn user_status(cs: u64) -> bool {
    cs & 3 == 3
}
pub fn exception_info(frame: &crate::task::Frame) -> (u64, u64) {
    let address;
    unsafe {
        core::arch::asm!("mov {}, cr2",out(reg)address,options(nomem,nostack,preserves_flags));
    }
    (
        if frame.registers[30] == 128 {
            0x15 << 26
        } else {
            (frame.registers[30] << 32) | (frame.registers[29] & 0xffff_ffff)
        },
        address,
    )
}
