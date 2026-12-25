#![no_std]
#![no_main]
//! QEMU-only: real IRQ delivery through the exact native vector and CPU handler.
//! Its emulated distributor has DS=1; no MediaTek MMIO or tablet claim is used.
use core::{
    arch::{asm, global_asm},
    fmt::Write,
    panic::PanicInfo,
    sync::atomic::{AtomicU64, Ordering},
};
#[path = "../../memory-probe/src/cpu_irq.rs"]
#[cfg(not(feature = "gpu-spi"))]
mod cpu_irq;
#[cfg(feature = "gpu-spi")]
mod spi;
global_asm!(
    ".equ OGEN_TIMER_IRQ, 1",
    include_str!("../../../boot-probe/entry.S")
);
static ENTRY: AtomicU64 = AtomicU64::new(0);
struct Console;
impl Write for Console {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        for byte in text.bytes() {
            for _ in 0..100_000 {
                if read(0x09000018) & (1 << 5) == 0 {
                    write(0x09000000, u32::from(byte));
                    break;
                }
            }
        }
        Ok(())
    }
}
fn read(address: usize) -> u32 {
    unsafe { core::ptr::read_volatile(address as *const u32) }
}
fn write(address: usize, value: u32) {
    unsafe {
        core::ptr::write_volatile(address as *mut u32, value);
        asm!("dsb sy", options(nostack));
    }
}
fn wait(address: usize, mask: u32) {
    for _ in 0..100_000 {
        if read(address) & mask == 0 {
            return;
        }
        core::hint::spin_loop();
    }
    panic!("GIC timeout");
}
fn qemu_gic() {
    const D: usize = 0x08000000;
    const R: usize = 0x080a0000;
    const S: usize = R + 0x10000;
    assert_eq!(read(D + 0xffe8) & 0xf0, 0x30);
    assert_ne!(read(D) & (1 << 6), 0);
    write(D, 1 << 6);
    wait(D, 1 << 31);
    write(D, (1 << 6) | (1 << 4));
    wait(D, 1 << 31);
    write(R + 0x14, read(R + 0x14) & !2);
    wait(R + 0x14, 4);
    write(S + 0x180, u32::MAX);
    wait(R, 8);
    write(S + 0x80, u32::MAX);
    write(S + 0xd00, 0);
    unsafe {
        core::ptr::write_volatile((S + 0x400 + 30) as *mut u8, 0x40);
    }
    write(S + 0xc04, read(S + 0xc04) & !(2 << 28));
    write(S + 0x280, 1 << 30);
    write(S + 0x100, 1 << 30);
    write(D, (1 << 6) | (1 << 4) | 2);
    wait(D, 1 << 31);
}
#[unsafe(no_mangle)]
extern "C" fn probe_main(_: usize, entry: u64, _: u64, _: u64, _: u64, sre: u64) -> ! {
    ENTRY.store(entry, Ordering::Relaxed);
    let _ = writeln!(
        Console,
        "IRQ_VECTOR_START entry_el={} sre={sre:x}",
        entry / 4
    );
    qemu_gic();
    #[cfg(feature = "gpu-spi")]
    spi::run(entry / 4);
    #[cfg(not(feature = "gpu-spi"))]
    timer_test(entry)
}
#[cfg(not(feature = "gpu-spi"))]
fn timer_test(entry: u64) -> ! {
    let cpu = cpu_irq::Cpu::prepare().expect("SRE unavailable");
    let state = cpu_irq::Cpu::observation();
    let _ = writeln!(
        Console,
        "IRQ_VECTOR_CPU mask={:x} mode={:x}",
        state.0, state.1
    );
    let hz: u64;
    unsafe {
        asm!("mrs {}, cntfrq_el0",out(reg)hz,options(nomem,nostack));
    }
    let measured = cpu_irq::measure(hz, || {});
    let _ = writeln!(
        Console,
        "IRQ_VECTOR_TIMER control={} isr={}",
        measured.timer_control, measured.pending_isr
    );
    cpu.restore();
    assert!(
        measured.interrupts >= 100
            && measured.unexpected == 0
            && measured.elapsed >= hz * 9 / 10
            && measured.elapsed <= hz * 2
    );
    let _ = writeln!(
        Console,
        "IRQ_VECTOR_PASS entry_el={} count={} elapsed={} hz={} unexpected=0",
        entry / 4,
        measured.interrupts,
        measured.elapsed,
        hz
    );
    poweroff()
}
fn poweroff() -> ! {
    unsafe {
        if ENTRY.load(Ordering::Relaxed) == 8 {
            asm!("smc #0",inout("x0")0x84000008u64=>_,options(nostack));
        } else {
            asm!("hvc #0",inout("x0")0x84000008u64=>_,options(nostack));
        }
    }
    loop {
        unsafe {
            asm!("wfe", options(nomem, nostack));
        }
    }
}
#[unsafe(no_mangle)]
extern "C" fn probe_exception(esr: u64, pc: u64) -> ! {
    let _ = writeln!(Console, "IRQ_VECTOR_FAIL esr={esr:x} pc={pc:x}");
    poweroff()
}
#[panic_handler]
fn panic(info: &PanicInfo<'_>) -> ! {
    let _ = writeln!(Console, "IRQ_VECTOR_FAIL {info}");
    poweroff()
}
