#![no_std]
#![no_main]
use core::{
    arch::{asm, global_asm},
    fmt::Write,
    panic::PanicInfo,
};
use gen_boot::fdt::Fdt;

#[path = "../../mt6763-tablet/probe.rs"]
#[cfg(not(feature = "qemu"))]
mod board;
#[path = "../../qemu-virt/probe.rs"]
#[cfg(feature = "qemu")]
mod board;
#[path = "../../mt6763-tablet/handoff.rs"]
#[cfg(not(feature = "qemu"))]
mod handoff;

global_asm!(include_str!("../entry.S"));

struct Console;
impl Write for Console {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        if cfg!(all(feature = "trace-only", not(feature = "qemu"))) {
            return Ok(());
        }
        for byte in text.bytes() {
            board::console(byte);
        }
        Ok(())
    }
}

#[cfg(not(feature = "qemu"))]
fn ticks() -> u64 {
    let value;
    unsafe {
        asm!("mrs {}, cntpct_el0", out(reg) value, options(nomem, nostack));
    }
    value
}
fn frequency() -> u64 {
    let value;
    unsafe {
        asm!("mrs {}, cntfrq_el0", out(reg) value, options(nomem, nostack));
    }
    value
}

#[unsafe(no_mangle)]
extern "C" fn probe_main(
    fdt_address: usize,
    entry_el: u64,
    entry_sctlr: u64,
    midr: u64,
    mpidr: u64,
) -> ! {
    board::trace(0x10, fdt_address as u64, entry_el);
    board::trace(0x12, entry_sctlr, frequency());
    let current_sctlr: u64;
    unsafe { asm!("mrs {}, sctlr_el1", out(reg) current_sctlr, options(nomem, nostack)) };
    board::trace(0x13, current_sctlr, 1);
    board::trace(0x14, midr, mpidr);
    marker(0);
    board::trace(0x11, fdt_address as u64, entry_el);
    let _ = writeln!(
        Console,
        "OGEN_NATIVE_PROBE entry_el={} dtb={:#x} timer={}",
        entry_el >> 2,
        fdt_address,
        frequency()
    );
    if !fdt_address.is_multiple_of(8) || !(0x4000_0000..0xffe0_0000).contains(&fdt_address) {
        let _ = writeln!(Console, "FDT address rejected");
        failure(4);
    }
    // The ARM64 boot ABI passes an aligned, readable DTB in x0. Validate its
    // bounded size before constructing the full slice; never scan arbitrary RAM.
    let header = unsafe { core::slice::from_raw_parts(fdt_address as *const u8, 40) };
    let size = Fdt::size(header).unwrap_or_else(|_| failure(5));
    marker(1);
    let data = unsafe { core::slice::from_raw_parts(fdt_address as *const u8, size) };
    let tree = Fdt::new(data).unwrap_or_else(|_| failure(6));
    board::prepare_trace(&tree).unwrap_or_else(|_| failure(11));
    board::configure_reset(&tree).unwrap_or_else(|_| failure(10));
    marker(2);
    board::trace(0x20, fdt_address as u64, size as u64);
    let _ = writeln!(Console, "FDT_VALID bytes={size}");
    #[cfg(feature = "qemu")]
    {
        let _ = tree;
        let _ = writeln!(Console, "PROBE_QEMU_PASS");
        reset();
    }
    #[cfg(not(feature = "qemu"))]
    {
        if cfg!(feature = "trace-only") {
            // No display contract or UART MMIO is needed to prove CPU/FDT
            // progress. Return before the firmware watchdog expires.
            board::trace(0x40, fdt_address as u64, entry_el);
            reset();
        }
        let fb = handoff::framebuffer(&tree).unwrap_or_else(|_| {
            let _ = writeln!(Console, "FRAMEBUFFER_CONTRACT_REJECTED");
            failure(7)
        });
        let _ = writeln!(Console, "FRAMEBUFFER_VALID {fb:?}");
        board::trace(0x30, fb.address as u64, entry_el);
        // A distinctive live pattern, not an OS mockup. No storage, credentials,
        // radio, PMIC or touch-controller writes occur in this experiment.
        let start = ticks();
        let rate = frequency();
        if !(1_000_000..=1_000_000_000).contains(&rate) {
            reset();
        }
        let mut frame = u64::MAX;
        while ticks().wrapping_sub(start) < rate * 45 {
            let second = ticks().wrapping_sub(start) / rate;
            if second == frame {
                core::hint::spin_loop();
                continue;
            }
            frame = second;
            for y in 0..fb.height {
                for x in 0..fb.width {
                    let ring = {
                        let dx = x as i32 - 400;
                        let dy = y as i32 - 500;
                        let distance = dx * dx + dy * dy;
                        (120 * 120..150 * 150).contains(&distance)
                    };
                    let progress = (100..700).contains(&x)
                        && (900..920).contains(&y)
                        && x - 100 < (45 - second) as usize * 600 / 45;
                    let cross = (388..412).contains(&x) && (455..545).contains(&y)
                        || (355..445).contains(&x) && (488..512).contains(&y);
                    let color = if ring {
                        0xff40_e6c8
                    } else if cross {
                        0xffe8_f8ff
                    } else if progress {
                        0xff80_94ff
                    } else {
                        0xff0a_101b
                    };
                    for buffer in 0..fb.buffers {
                        unsafe {
                            core::ptr::write_volatile(
                                (fb.address as *mut u32)
                                    .add(buffer * fb.stride * fb.height + y * fb.stride + x),
                                color,
                            );
                        }
                    }
                }
            }
            unsafe {
                asm!("dsb sy", options(nostack));
            }
            if second == 0 {
                board::trace(0x32, ticks().wrapping_sub(start), rate);
            }
            board::trace(0x31, second, entry_el);
        }
        board::trace(0x41, ticks().wrapping_sub(start), rate);
        let _ = writeln!(Console, "PROBE_DONE resetting");
        reset()
    }
}

fn marker(stage: u32) {
    if !cfg!(feature = "trace-only") {
        board::marker(stage);
    }
}

fn reset() -> ! {
    board::reset()
}

fn failure(stage: u32) -> ! {
    board::trace(0x80 + stage, 0, 0);
    let _ = writeln!(Console, "PROBE_FAILED stage={stage}");
    marker(stage);
    #[cfg(not(feature = "qemu"))]
    {
        let rate = frequency();
        if !cfg!(feature = "trace-only") && (1_000_000..=1_000_000_000).contains(&rate) {
            let start = ticks();
            while ticks().wrapping_sub(start) < rate * 12 {
                core::hint::spin_loop();
            }
        }
    }
    reset()
}

#[unsafe(no_mangle)]
extern "C" fn probe_exception(esr: u64, pc: u64) -> ! {
    board::trace(0xe1, esr, pc);
    let _ = writeln!(Console, "PROBE_EXCEPTION esr={esr:#x} pc={pc:#x}");
    // Preserve the exception syndrome and PC across the reset.
    reset()
}

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    let _ = writeln!(Console, "PROBE_PANIC");
    failure(9)
}
