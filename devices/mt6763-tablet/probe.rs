//! Bounded, non-persistent instrumentation for this exact board only.
//! The early marker uses the scanout reservation observed in both the packed
//! handoff tag and LK display registers. It is diagnostic, not a fallback BSP.
use core::arch::asm;
use core::sync::atomic::{AtomicBool, Ordering};
use gen_boot::{Error, fdt::Fdt};

#[path = "port/src/diagnostic.rs"]
mod diagnostic;
#[path = "port/src/retained.rs"]
mod retained;
#[path = "port/src/uart.rs"]
mod uart;

static TRACE_RESERVATION_VALID: AtomicBool = AtomicBool::new(false);
static TRACE_BUSY: AtomicBool = AtomicBool::new(false);
static mut TRACE_LOG: diagnostic::Log = diagnostic::Log::new();

struct TraceGuard;
impl Drop for TraceGuard {
    fn drop(&mut self) {
        TRACE_BUSY.store(false, Ordering::Release);
    }
}

pub fn prepare_trace(tree: &Fdt<'_>) -> Result<(), Error> {
    crate::handoff::trace_console(tree)?;
    TRACE_RESERVATION_VALID.store(true, Ordering::Relaxed);
    Ok(())
}

pub fn trace(stage: u32, a: u64, b: u64) {
    // A synchronous fault in the logger must be able to reset, never recurse
    // into the same storage or spin on a lock held by its interrupted context.
    if TRACE_BUSY
        .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
        .is_err()
    {
        return;
    }
    let _guard = TraceGuard;
    // SRAM is an early fallback only. Once the validated RAM console is in
    // use, do not require mappings for unrelated firmware SRAM neighbors.
    if !TRACE_RESERVATION_VALID.load(Ordering::Relaxed) {
        retained_progress(stage);
    }
    // Sole boot CPU, with interrupts masked. The non-blocking guard prevents
    // any exception reentry from aliasing this mutable log.
    let encoded = unsafe {
        let log = &mut *core::ptr::addr_of_mut!(TRACE_LOG);
        log.record(stage, a, b);
        log.encode()
    };
    // Exact installed-kernel parameters, recouped against the FDT reservation:
    // 0x54410000 + 0xe0000 - console(0x40000) - ftrace(0x1000) - pmsg(0x10000).
    // Host preflight verifies these values and ECC=0 before every diagnostic.
    // Before decoding the current firmware tree, require a valid old header.
    // Afterwards the exact reservation is known and can be initialized even
    // when a full firmware reset discarded its previous contents.
    const BASE: usize = 0x5449_f000;
    const CAPACITY: u32 = 0x40000 - 12;
    unsafe {
        let header = BASE as *mut u32;
        if !TRACE_RESERVATION_VALID.load(Ordering::Relaxed) {
            if core::ptr::read_volatile(header) != gen_boot::trace::SIGNATURE {
                return;
            }
            let start = core::ptr::read_volatile(header.add(1));
            let size = core::ptr::read_volatile(header.add(2));
            if start > size || size > CAPACITY {
                return;
            }
        }
        let bytes = encoded.bytes();
        // Invalidate first, commit the signature last. An interrupted write
        // cannot publish an out-of-bounds console to the next diagnostic reader.
        core::ptr::write_volatile(header, 0);
        asm!("dsb sy", options(nostack));
        for (index, byte) in bytes.iter().enumerate().skip(4) {
            core::ptr::write_volatile((BASE as *mut u8).add(index), *byte);
        }
        asm!("dsb sy", options(nostack));
        core::ptr::write_volatile(header, gen_boot::trace::SIGNATURE);
        asm!("dsb sy", options(nostack));
    }
}

fn retained_progress(stage: u32) {
    let Ok(stage) = u8::try_from(stage) else {
        return;
    };
    let level: u64;
    // This adapter is compiled only for the verified T40 diagnostic. The SRAM
    // location and 2 KiB bound are used by its exact LK; malformed or absent
    // headers are left untouched. One kernel-owned progress word is written.
    unsafe { asm!("mrs {}, CurrentEL", out(reg) level, options(nomem, nostack)) };
    let Ok(value) = retained::progress(stage, (level >> 2) as u8) else {
        return;
    };
    let mut header = [0; retained::HEADER_WORDS];
    for (index, word) in header.iter_mut().enumerate() {
        *word = unsafe { core::ptr::read_volatile((retained::ADDRESS as *const u32).add(index)) };
    }
    let Ok(index) = retained::progress_word(&header) else {
        return;
    };
    unsafe {
        core::ptr::write_volatile((retained::ADDRESS as *mut u32).add(index), value);
        asm!("dsb sy", options(nostack));
    }
}

pub fn configure_reset(tree: &Fdt<'_>) -> Result<(), Error> {
    if tree.required("/psci", "method")? != b"smc\0" {
        return Err(Error::Invalid);
    }
    Ok(())
}

struct FirmwareUart;
impl uart::Registers for FirmwareUart {
    fn read(&mut self, offset: u16) -> Result<u32, uart::Error> {
        if !matches!(offset, 0x0c | 0x14) {
            return Err(uart::Error::Transport);
        }
        // SAFETY: this exact board's firmware-configured UART0, MMU disabled;
        // only the observed line-control and line-status registers are read.
        Ok(unsafe { core::ptr::read_volatile((0x1100_2000 + usize::from(offset)) as *const u32) })
    }

    fn write(&mut self, offset: u16, value: u32) -> Result<(), uart::Error> {
        if offset != 0 || value > 255 {
            return Err(uart::Error::Transport);
        }
        // SAFETY: sole early-console owner. transmit checked DLAB and THRE;
        // this cannot select a clock, divisor, pinmux or DMA register.
        unsafe { core::ptr::write_volatile(0x1100_2000 as *mut u32, value) };
        Ok(())
    }
}

pub fn console(byte: u8) {
    let _ = uart::transmit(&mut FirmwareUart, byte, 10_000);
}

pub fn marker(stage: u32) {
    let color = match stage {
        0 => 0xff30_60ff,
        1 => 0xff80_40ff,
        2 => 0xffff_a040,
        3 => 0xff40_e6c8,
        _ => 0xffff_3040,
    };
    // LK keeps an opaque console overlay above layer0. Update all three
    // *observed* 800x1280 BGRA8888 buffers, never the DAL tail of the reservation.
    for buffer in 0..3 {
        for y in 0..1280 {
            for x in 0..800 {
                let pixel = if y < 60 || (500..780).contains(&y) && (160..640).contains(&x) {
                    color
                } else {
                    0xff0a_101b
                };
                unsafe {
                    core::ptr::write_volatile(
                        (0x7f14_0000 as *mut u32).add(buffer * 800 * 1280 + y * 800 + x),
                        pixel,
                    );
                }
            }
        }
    }
    unsafe {
        asm!("dsb sy", options(nostack));
    }
}

pub fn reset() -> ! {
    reset_with(|| {})
}

/// Let a board checkpoint keep its inherited watchdog alive while waiting
/// for the physical USB handoff. A fault path uses reset() without feeding.
pub fn reset_with(mut heartbeat: impl FnMut()) -> ! {
    if cfg!(feature = "trace-only") {
        // Leave time to remove USB/VBUS after recovery handoff. Otherwise this
        // board can boot its charging kernel, consuming retained diagnostics
        // before the normal system exposes them over ADB.
        let rate: u64;
        let start: u64;
        unsafe {
            asm!("mrs {}, cntfrq_el0", out(reg) rate, options(nomem, nostack));
            asm!("mrs {}, cntpct_el0", out(reg) start, options(nomem, nostack));
        }
        if (1_000_000..=1_000_000_000).contains(&rate) {
            let elapsed = loop {
                heartbeat();
                let now: u64;
                unsafe { asm!("mrs {}, cntpct_el0", out(reg) now, options(nomem, nostack)) };
                let elapsed = now.wrapping_sub(start);
                if elapsed >= rate * retained::TRACE_RESET_SECONDS {
                    break elapsed;
                }
                core::hint::spin_loop();
            };
            trace(0x42, elapsed, rate);
        }
    }
    // PSCI v0.2 SMC conduit observed in the board DT, no PMIC writes.
    unsafe {
        asm!("smc #0", inout("x0") 0x84000009u64 => _, out("x1") _, out("x2") _, out("x3") _, options(nostack));
    }
    loop {
        unsafe {
            asm!("wfe", options(nomem, nostack));
        }
    }
}
