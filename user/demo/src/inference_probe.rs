//! Host-selected negative probe. Never part of an application permission API.
pub fn unowned_syscall() -> i64 {
    #[cfg(target_arch = "x86_64")]
    unsafe {
        core::arch::asm!("syscall",inlateout("rax")39u64=>_,lateout("rcx")_,lateout("r11")_,options(nostack));
    }
    118 // Reaching here means the native gate incorrectly returned to legacy.
}
