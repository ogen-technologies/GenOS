//! Inference-only FP state. Legacy apps remain softfloat. The explicit AVX2
//! profile admits only x87/SSE/AVX (XCR0=7), never AVX512, AMX or dynamic XSAVE.
use core::arch::asm;
#[cfg(feature = "inference-avx2")]
const BYTES: usize = 1024;
#[cfg(not(feature = "inference-avx2"))]
const BYTES: usize = 512;
#[repr(C, align(64))]
pub struct State {
    bytes: [u8; BYTES],
}
impl State {
    pub const fn empty() -> Self {
        Self { bytes: [0; BYTES] }
    }
    /// # Safety
    /// CPU0, IRQ masked, no SIMD owner active; state belongs to this capsule.
    pub unsafe fn initialize(&mut self) {
        unsafe {
            self.erase();
            #[cfg(feature = "inference-avx2")]
            {
                let mut cr4: usize;
                asm!("mov {},cr4",out(reg)cr4,options(nomem,nostack,preserves_flags));
                asm!("mov cr4,{}",in(reg)cr4|(1<<18)|(1<<10),options(nostack,preserves_flags));
                asm!("xsetbv",in("ecx")0u32,in("eax")7u32,in("edx")0u32,options(nostack));
            }
            enable();
            #[cfg(feature = "inference-avx2")]
            asm!("vzeroall", options(nostack));
            asm!(
                "fninit",
                "fldz",
                "fldz",
                "fldz",
                "fldz",
                "fldz",
                "fldz",
                "fldz",
                "fldz",
                "fninit",
                "pxor xmm0,xmm0",
                "pxor xmm1,xmm1",
                "pxor xmm2,xmm2",
                "pxor xmm3,xmm3",
                "pxor xmm4,xmm4",
                "pxor xmm5,xmm5",
                "pxor xmm6,xmm6",
                "pxor xmm7,xmm7",
                "pxor xmm8,xmm8",
                "pxor xmm9,xmm9",
                "pxor xmm10,xmm10",
                "pxor xmm11,xmm11",
                "pxor xmm12,xmm12",
                "pxor xmm13,xmm13",
                "pxor xmm14,xmm14",
                "pxor xmm15,xmm15",
                options(nostack)
            );
            let mxcsr = 0x1f80u32;
            asm!("ldmxcsr [{}]",in(reg)&mxcsr,options(nostack,readonly));
            self.save();
            disable();
        }
    }
    /// # Safety
    /// Only the running inference task owns CPU SSE2 and IRQ is masked.
    pub unsafe fn save(&mut self) {
        unsafe {
            enable();
            #[cfg(not(feature = "inference-avx2"))]
            asm!("fxsave64 [{}]",in(reg)self.bytes.as_mut_ptr(),options(nostack));
            #[cfg(feature = "inference-avx2")]
            asm!("xsave64 [{}]",in(reg)self.bytes.as_mut_ptr(),in("eax")7u32,in("edx")0u32,options(nostack));
        }
    }
    /// # Safety
    /// Valid state originally saved here; return directly to its owning task.
    pub unsafe fn restore(&self) {
        unsafe {
            enable();
            #[cfg(not(feature = "inference-avx2"))]
            asm!("fxrstor64 [{}]",in(reg)self.bytes.as_ptr(),options(nostack));
            #[cfg(feature = "inference-avx2")]
            asm!("xrstor64 [{}]",in(reg)self.bytes.as_ptr(),in("eax")7u32,in("edx")0u32,options(nostack));
        }
    }
    pub fn erase(&mut self) {
        for byte in &mut self.bytes {
            unsafe { core::ptr::write_volatile(byte, 0) }
        }
    }
}
/// # Safety
/// CPU0 under its IRQ-masked FP owner gate; no other FP context is live.
pub unsafe fn enable() {
    unsafe {
        let mut cr0: usize;
        asm!("mov {},cr0",out(reg)cr0,options(nomem,nostack,preserves_flags));
        asm!("mov cr0,{}",in(reg)cr0&!12usize,options(nostack,preserves_flags));
    }
}
/// # Safety
/// CPU0 under its IRQ-masked FP owner gate; its private state was saved first.
pub unsafe fn disable() {
    unsafe {
        enable();
        #[cfg(feature = "inference-avx2")]
        asm!("vzeroall", options(nostack));
        asm!(
            "fninit",
            "fldz",
            "fldz",
            "fldz",
            "fldz",
            "fldz",
            "fldz",
            "fldz",
            "fldz",
            "fninit",
            "pxor xmm0,xmm0",
            "pxor xmm1,xmm1",
            "pxor xmm2,xmm2",
            "pxor xmm3,xmm3",
            "pxor xmm4,xmm4",
            "pxor xmm5,xmm5",
            "pxor xmm6,xmm6",
            "pxor xmm7,xmm7",
            "pxor xmm8,xmm8",
            "pxor xmm9,xmm9",
            "pxor xmm10,xmm10",
            "pxor xmm11,xmm11",
            "pxor xmm12,xmm12",
            "pxor xmm13,xmm13",
            "pxor xmm14,xmm14",
            "pxor xmm15,xmm15",
            options(nostack)
        );
        let mxcsr = 0x1f80u32;
        asm!("ldmxcsr [{}]",in(reg)&mxcsr,options(nostack,readonly));
        let mut cr0: usize;
        asm!("mov {},cr0",out(reg)cr0,options(nomem,nostack,preserves_flags));
        asm!("mov cr0,{}",in(reg)cr0|12usize,options(nostack,preserves_flags));
    }
}
pub fn supported() -> bool {
    let cpu = unsafe { core::arch::x86_64::__cpuid(1) };
    if cpu.edx & (7 << 24) != (7 << 24) {
        return false;
    }
    #[cfg(not(feature = "inference-avx2"))]
    {
        cpu.ecx & (1 << 28) == 0
    }
    #[cfg(feature = "inference-avx2")]
    {
        let features = (1 << 12) | (1 << 26) | (1 << 28) | (1 << 29);
        let maximum = unsafe { core::arch::x86_64::__cpuid(0) }.eax;
        let extended = unsafe { core::arch::x86_64::__cpuid_count(7, 0) };
        if maximum < 13
            || cpu.ecx & features != features
            || extended.ebx & ((1 << 5) | (1 << 8)) != ((1 << 5) | (1 << 8))
        {
            return false;
        }
        let area = unsafe { core::arch::x86_64::__cpuid_count(13, 2) };
        area.eax == 256 && area.ebx == 576 && area.ebx + area.eax <= BYTES as u32
    }
}
/// # Safety
/// CPU0 under the capsule exception/return gate, with interrupts masked.
pub unsafe fn fs() -> u64 {
    unsafe {
        let lo: u32;
        let hi: u32;
        asm!("rdmsr",in("ecx")0xc0000100u32,out("eax")lo,out("edx")hi,options(nostack));
        u64::from(lo) | (u64::from(hi) << 32)
    }
}
/// # Safety
/// CPU0 under its IRQ-masked gate. Value is zero or an admitted private TLS base.
pub unsafe fn set_fs(value: u64) {
    unsafe {
        asm!("wrmsr",in("ecx")0xc0000100u32,in("eax")value as u32,in("edx")(value>>32)as u32,options(nostack));
    }
}
