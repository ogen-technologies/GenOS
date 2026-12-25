#[cfg(any(feature = "platform-mt6763", feature = "cpu-scaler-selftest"))]
pub mod copy;
pub mod memory;
pub mod mmio;
mod raster;
pub mod scaler;
pub mod timer;

/// Mask IRQs on the sole supervisor CPU and return the exact previous mask.
pub fn disable_interrupts() -> u64 {
    let previous;
    unsafe {
        core::arch::asm!("mrs {}, daif", "msr daifset, #0xf", out(reg) previous, options(nostack,preserves_flags));
    }
    previous
}
/// Restore only a mask previously read by this privileged CPU.
pub fn restore_interrupts(previous: u64) {
    unsafe {
        core::arch::asm!("msr daif, {}", in(reg) previous, options(nostack,preserves_flags));
    }
}
pub fn enable_interrupts() {
    unsafe {
        core::arch::asm!("msr daifclr, #2", options(nostack, preserves_flags));
    }
}
pub fn user_status(status: u64) -> bool {
    status & 15 == 0
}
pub fn exception_info(_frame: &crate::task::Frame) -> (u64, u64) {
    let syndrome;
    let address;
    unsafe {
        core::arch::asm!("mrs {}, esr_el1", "mrs {}, far_el1", out(reg) syndrome, out(reg) address, options(nomem,nostack));
    }
    (syndrome, address)
}
