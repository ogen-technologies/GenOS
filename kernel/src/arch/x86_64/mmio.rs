//! Exclusive mapped device access. All widths/ranges are admitted by the BSP.
use core::sync::atomic::{Ordering, compiler_fence};
pub fn barrier() {
    compiler_fence(Ordering::SeqCst);
    unsafe {
        core::arch::asm!("mfence", options(nostack, preserves_flags));
    }
    compiler_fence(Ordering::SeqCst);
}
pub unsafe fn read8(a: usize) -> u8 {
    unsafe { (a as *const u8).read_volatile() }
}
pub unsafe fn read16(a: usize) -> u16 {
    unsafe { (a as *const u16).read_volatile() }
}
pub unsafe fn read32(a: usize) -> u32 {
    unsafe { (a as *const u32).read_volatile() }
}
pub unsafe fn write8(a: usize, v: u8) {
    unsafe { (a as *mut u8).write_volatile(v) }
}
pub unsafe fn write16(a: usize, v: u16) {
    unsafe { (a as *mut u16).write_volatile(v) }
}
pub unsafe fn write32(a: usize, v: u32) {
    unsafe { (a as *mut u32).write_volatile(v) }
}
pub unsafe fn in8(port: u16) -> u8 {
    let v;
    unsafe {
        core::arch::asm!("in al, dx",in("dx")port,out("al")v,options(nostack,preserves_flags));
    }
    v
}
pub unsafe fn out8(port: u16, value: u8) {
    unsafe {
        core::arch::asm!("out dx, al",in("dx")port,in("al")value,options(nostack,preserves_flags));
    }
}
pub unsafe fn in32(port: u16) -> u32 {
    let v;
    unsafe {
        core::arch::asm!("in eax, dx",in("dx")port,out("eax")v,options(nostack,preserves_flags));
    }
    v
}
pub unsafe fn out32(port: u16, value: u32) {
    unsafe {
        core::arch::asm!("out dx, eax",in("dx")port,in("eax")value,options(nostack,preserves_flags));
    }
}
