//! Narrow ARM64 call boundary for this exact firmware. Never selected by FDT
//! strings or a command supplied by an application. Returns samples privately.
use core::arch::asm;
use ogen_t40_port::entropy;

/// # Safety
/// The exact firmware ABI and board identity have been verified, the SMC conduit
/// is available at EL1 and the caller exclusively owns the RNG health state.
pub unsafe fn sample() -> [u32; 4] {
    let (a, b, c, d): (u64, u64, u64, u64);
    unsafe {
        asm!("smc #0",inout("x0")entropy::COMMAND=>a,inout("x1")entropy::MAGIC=>b,
        inout("x2")0u64=>c,inout("x3")0u64=>d,inout("x4")0u64=>_,inout("x5")0u64=>_,
        inout("x6")0u64=>_,inout("x7")0u64=>_,clobber_abi("C"),options(nostack));
    }
    [a as u32, b as u32, c as u32, d as u32]
}
