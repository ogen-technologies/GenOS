//! Scalar ABI for bounded SSE2 leaves. Explicit assembly keeps the guest's
//! soft-float compiler from scalarizing vector code or using SIMD elsewhere.
core::arch::global_asm!(include_str!("pixel_rows.S"), options(raw));
unsafe extern "C" {
    pub(super) fn ogen_x86_vertical(
        a: *const u32,
        b: *const u32,
        out: *mut u32,
        blocks: usize,
        weight: u32,
    );
    pub(super) fn ogen_x86_horizontal(source: *const u32, out: *mut u32, blocks: usize);
    pub(super) fn ogen_x86_tint(
        source: *const u32,
        out: *mut u32,
        blocks: usize,
        color: u32,
        weight: u32,
        opacity: u32,
    );
    pub(super) fn ogen_x86_wallpaper(
        sharp: *const u32,
        frost: *const u32,
        out: *mut u32,
        blocks: usize,
        weight: u32,
        shade: u32,
    );
}
