//! Streaming XRGB -> opaque scanout with GPRs only. The board owns mapping and
//! one final publication barrier; no display address or MMIO policy lives here.
use core::arch::asm;
/// # Safety
/// Positive even word count, readable/writable disjoint extents, 8-byte
/// alignment, and normal-memory mappings (including validated normal NC scanout).
pub unsafe fn opaque_copy(mut source: *const u64, mut target: *mut u64, words: usize) {
    assert!(words > 0 && words.is_multiple_of(2));
    let chunks = words / 8;
    let opaque = 0xff00_0000_ff00_0000u64;
    if chunks > 0 {
        unsafe {
            asm!(
            "2:",
            "ldp x8, x9, [{source}], #16", "ldp x10, x11, [{source}], #16",
            "ldp x12, x13, [{source}], #16", "ldp x14, x15, [{source}], #16",
            "orr x8, x8, {opaque}","orr x9, x9, {opaque}",
            "orr x10, x10, {opaque}","orr x11, x11, {opaque}",
            "orr x12, x12, {opaque}","orr x13, x13, {opaque}",
            "orr x14, x14, {opaque}","orr x15, x15, {opaque}",
            "stp x8, x9, [{target}], #16", "stp x10, x11, [{target}], #16",
            "stp x12, x13, [{target}], #16", "stp x14, x15, [{target}], #16",
            "subs {chunks}, {chunks}, #1", "b.ne 2b",
            source=inout(reg)source,target=inout(reg)target,chunks=inout(reg)chunks=>_,opaque=in(reg)opaque,
            out("x8")_,out("x9")_,out("x10")_,out("x11")_,out("x12")_,out("x13")_,out("x14")_,out("x15")_,options(nostack));
        }
    }
    let pairs = words % 8 / 2;
    if pairs > 0 {
        unsafe {
            asm!("2:","ldp x8, x9, [{source}], #16","orr x8, x8, {opaque}","orr x9, x9, {opaque}",
            "stp x8, x9, [{target}], #16","subs {pairs}, {pairs}, #1","b.ne 2b",
            source=inout(reg)source=>_,target=inout(reg)target=>_,pairs=inout(reg)pairs=>_,opaque=in(reg)opaque,
            out("x8")_,out("x9")_,options(nostack));
        }
    }
}
