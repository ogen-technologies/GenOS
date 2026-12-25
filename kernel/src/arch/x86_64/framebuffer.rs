//! Ordered, opaque stores to an already validated packed GOP scanline.
/// Copy exactly `count` 32-bit pixels, without SIMD state or speculative reads.
///
/// # Safety
/// `source` must own `count` readable aligned u32s and `target` must own that
/// many writable aligned u32s in the mapped framebuffer. They cannot overlap.
/// Caller retains ownership and performs the display barrier after all rows.
pub unsafe fn copy_scanline(source: *const u32, target: *mut u32, count: usize) {
    // No pure/readonly/nomem: the compiler must observe both the source reads
    // and the externally visible stores. REP has no read-ahead past RCX and
    // works with the mapped device framebuffer. DF is restored to ABI zero.
    unsafe {
        core::arch::asm!("cld", "rep movsq",
            inout("rsi") source => _, inout("rdi") target => _,
            inout("rcx") count / 2 => _, options(nostack));
        if !count.is_multiple_of(2) {
            target
                .add(count - 1)
                .write_volatile(source.add(count - 1).read());
        }
    }
}

/// Exact comparison with a readable, exclusively owned linear framebuffer.
///
/// # Safety
/// Both ranges contain `count` initialized u32s. The display driver guarantees
/// that framebuffer reads have no device side effects and no other writer.
unsafe fn equal(source: *const u32, target: *const u32, count: usize) -> bool {
    if count >= 2 {
        let same: u8;
        unsafe {
            core::arch::asm!("cld", "repe cmpsq", "sete {same}",
                same = lateout(reg_byte) same,
                inout("rsi") source => _, inout("rdi") target => _,
                inout("rcx") count / 2 => _, options(nostack));
        }
        if same == 0 {
            return false;
        }
    }
    count.is_multiple_of(2)
        || unsafe { source.add(count - 1).read() == target.add(count - 1).read_volatile() }
}

/// Compare bounded 64-pixel blocks and write only changed blocks. No history
/// buffer, hash collision, allocation or private retained image is introduced.
/// Security covers deliberately use `copy_scanline` instead.
///
/// # Safety
/// The contracts of `copy_scanline` and `equal` both apply to these ranges.
pub unsafe fn update_scanline(source: *const u32, target: *mut u32, count: usize) -> usize {
    let mut written = 0;
    for left in (0..count).step_by(64) {
        let length = (count - left).min(64);
        unsafe {
            let from = source.add(left);
            let to = target.add(left);
            if !equal(from, to, length) {
                copy_scanline(from, to, length);
                written += length;
            }
        }
    }
    written
}
