//! Final supervisor handoff. The service has already closed applications and
//! synchronized its sole block device; only the BSP can control the supply.
use crate::platform;
use core::arch::asm;
use gen_hal::{Platform, Region};
use gen_system::power::{Action, Failure};
unsafe extern "C" {
    static __data_start: u8;
    static __data_end: u8;
    static __stack_bottom: u8;
    static __stack_top: u8;
    static __service_stack_bottom: u8;
    static __service_stack_top: u8;
    static __resident_stack_bottom: u8;
    static __resident_stack_top: u8;
    static __interactive_stack_bottom: u8;
    static __interactive_stack_top: u8;
}
fn clean(region: Region, line: usize) {
    if let Some(end) = region.end() {
        for address in (region.start..end).step_by(line) {
            // Only mapped normal memory; unmapped stack guards and MMIO/DMA
            // are excluded. Publish key/buffer zeroization beyond CPU caches.
            unsafe {
                #[cfg(target_arch = "aarch64")]
                asm!("dc cvac, {}",in(reg)address,options(nostack));
                #[cfg(target_arch = "x86_64")]
                asm!("clflush [{}]",in(reg)address,options(nostack));
            }
        }
    }
}
pub fn execute(action: Action) -> Result<core::convert::Infallible, Failure> {
    if !platform::Active::power_capabilities().supports(action) {
        return Err(Failure::Unavailable);
    }
    let _guard = crate::scheduler::InterruptGuard::new();
    #[cfg(target_arch = "aarch64")]
    let ctr: u64;
    #[cfg(target_arch = "aarch64")]
    unsafe {
        asm!("mrs {}, ctr_el0",out(reg)ctr,options(nomem,nostack));
    }
    #[cfg(target_arch = "aarch64")]
    let line = 4usize << ((ctr >> 16) & 15);
    #[cfg(target_arch = "x86_64")]
    let line = 64;
    if !(16..=4096).contains(&line) {
        return Err(Failure::Firmware);
    }
    for (start, end) in [
        (
            &raw const __data_start as usize,
            &raw const __data_end as usize,
        ),
        (
            &raw const __stack_bottom as usize,
            &raw const __stack_top as usize,
        ),
        (
            &raw const __service_stack_bottom as usize,
            &raw const __service_stack_top as usize,
        ),
        (
            &raw const __resident_stack_bottom as usize,
            &raw const __resident_stack_top as usize,
        ),
        (
            &raw const __interactive_stack_bottom as usize,
            &raw const __interactive_stack_top as usize,
        ),
    ] {
        clean(Region::new(start, end - start), line);
    }
    if let Some(heap) = platform::Active::HEAP {
        clean(heap, line);
    }
    unsafe {
        #[cfg(target_arch = "x86_64")]
        asm!("mfence", options(nostack));
        #[cfg(target_arch = "aarch64")]
        asm!("dsb sy", "isb", options(nostack));
    }
    platform::Active::power(action)
}
