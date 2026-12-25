//! Boot-only GPU control IRQ trial, after the normal kernel IRQ path is ready.
use super::spi_route::{Bus, PolarityBus};
use core::{
    arch::asm,
    sync::atomic::{AtomicBool, AtomicU32, Ordering},
};
use ogen_t40_port::gpu::irq::{self, Lease, Security, Snapshot};
use ogen_t40_port::gpu::polarity::{self, Line, Polarity};
pub const ENABLED: bool = match option_env!("OGEN_T40_GPU_IRQ") {
    Some(v) => v.len() == 1 && v.as_bytes()[0] == b'1',
    None => false,
};
#[used]
static MODE: &[u8] = if ENABLED {
    b"OGEN_NATIVE_GPU_IRQ_PROBE_V1"
} else {
    b"OGEN_NATIVE_GPU_IRQ_DISABLED_V1"
};
const INTID: u32 = 290;
const GPU: usize = 0x13040000;
static OWNED: AtomicBool = AtomicBool::new(false);
static COUNT: AtomicU32 = AtomicU32::new(0);
static RAW: AtomicU32 = AtomicU32::new(0);
static BAD: AtomicBool = AtomicBool::new(false);
static mut REPORT: Option<Report> = None;
#[derive(Clone, Copy)]
pub struct Report {
    pub before: Option<Snapshot>,
    pub count: u32,
    pub raw: u32,
    pub error: u8,
    pub restore_error: u8,
    pub source_masked: bool,
    pub route_restored: bool,
    pub polarity_before: Option<u32>,
    pub polarity_configured: Option<u32>,
    pub polarity_restored: bool,
    pub last_register: u32,
    pub last_value: u64,
}
impl Report {
    pub fn code(self) -> u32 {
        (u32::from(self.error) << 24)
            | (u32::from(self.restore_error) << 16)
            | (self.count.min(255) << 8)
            | (u32::from(self.source_masked) << 1)
            | u32::from(self.route_restored && self.polarity_restored)
    }
}
pub fn marker() {
    core::hint::black_box(MODE);
}
pub fn snapshot() -> Option<Report> {
    if !ENABLED {
        return None;
    }
    let _guard = crate::scheduler::InterruptGuard::new();
    unsafe { REPORT }
}
fn gpu_read(offset: usize) -> u32 {
    unsafe { crate::arch::aarch64::mmio::read32(GPU + offset) }
}
fn gpu_write(offset: usize, value: u32) {
    // Three reviewed control operations; never an arbitrary GPU command.
    assert!(matches!(
        (offset, value),
        (0x28, 0 | 0x100) | (0x24, 0x100) | (0x30, 1)
    ));
    unsafe {
        crate::arch::aarch64::mmio::write32(GPU + offset, value);
    }
    crate::arch::aarch64::mmio::barrier();
}
/// Constant work only: mask and acknowledge, retain numeric status, then EOI
/// in the ordinary kernel IRQ path. No waiting, trace encoding or allocation.
pub fn interrupt(intid: u32) -> bool {
    if !ENABLED || intid != INTID || !OWNED.load(Ordering::Acquire) {
        return false;
    }
    let status = gpu_read(0x2c);
    gpu_write(0x28, 0);
    gpu_write(0x24, 0x100);
    RAW.store(status, Ordering::Relaxed);
    if status != 0x100 {
        BAD.store(true, Ordering::Relaxed);
    }
    COUNT.fetch_add(1, Ordering::Release);
    true
}
struct Source {
    polarity: Polarity,
    bus: PolarityBus,
    failed: bool,
}
impl Default for Source {
    fn default() -> Self {
        Self {
            polarity: Polarity::default(),
            bus: PolarityBus::new(Line::Control),
            failed: false,
        }
    }
}
impl irq::LevelSource for Source {
    fn quiesce(&mut self) -> Result<(), irq::Error> {
        // SPI ownership was checked before reaching this board-specific step.
        gpu_write(0x28, 0);
        gpu_write(0x24, 0x100);
        if gpu_read(0x28) != 0 || gpu_read(0x2c) != 0 || gpu_read(0x20) & 0x181 != 0 {
            return Err(irq::Error::Readback);
        }
        let result = self.polarity.configure(&mut self.bus);
        self.failed = result.is_err();
        result
    }
}
fn events() -> Result<(), u8> {
    for expected in 1..=2 {
        gpu_write(0x24, 0x100);
        if gpu_read(0x20) & 0x181 != 0 {
            return Err(0x41);
        }
        gpu_write(0x28, 0x100);
        if gpu_read(0x28) != 0x100 {
            return Err(0x42);
        }
        gpu_write(0x30, 1);
        let start = super::super::ticks();
        let mut completed = false;
        for _ in 0..100_000 {
            if COUNT.load(Ordering::Acquire) >= expected {
                completed = true;
                break;
            }
            if super::super::ticks().wrapping_sub(start) >= super::super::HZ / 2 {
                break;
            }
            super::feed();
            core::hint::spin_loop();
        }
        if !completed {
            return Err(0x43);
        }
        if COUNT.load(Ordering::Acquire) != expected
            || BAD.load(Ordering::Relaxed)
            || gpu_read(0x28) != 0
            || gpu_read(0x2c) != 0
            || gpu_read(0x20) & 0x181 != 0
        {
            return Err(0x44);
        }
    }
    Ok(())
}
/// Called exactly once inside the powered identity owner, after the masked
/// reset probe succeeded and after timer::init installed the kernel IRQ path.
/// A false result prohibits power-off until the armed Fastboot reset.
pub fn run() -> bool {
    if !ENABLED {
        return true;
    }
    let mut report = Report {
        before: None,
        count: 0,
        raw: 0,
        error: 0,
        restore_error: 0,
        source_masked: false,
        route_restored: false,
        polarity_before: None,
        polarity_configured: None,
        polarity_restored: false,
        last_register: 0,
        last_value: 0,
    };
    let daif: u64;
    let mpidr: u64;
    unsafe {
        asm!("mrs {}, daif",out(reg)daif,options(nomem,nostack));
        asm!("mrs {}, mpidr_el1",out(reg)mpidr,options(nomem,nostack));
    }
    let mut bus = Bus::new(Line::Control);
    let mut lease = Lease::new(INTID, Security::TwoWorlds).unwrap();
    let mut source = Source::default();
    if daif & 0x80 != 0 || mpidr & 0xff00ffffff != 0 || OWNED.load(Ordering::Acquire) {
        report.error = 0x40;
        // Do not disturb another owner or touch hardware from the wrong CPU.
        unsafe {
            REPORT = Some(report);
        }
        return false;
    } else {
        report.before = lease.snapshot(&mut bus).ok();
        let prepared = {
            let _guard = crate::scheduler::InterruptGuard::new();
            gpu_write(0x28, 0);
            gpu_write(0x24, 0x100);
            if gpu_read(0x28) != 0 || gpu_read(0x2c) != 0 || gpu_read(0x20) & 0x181 != 0 {
                Err(irq::Error::Readback)
            } else {
                COUNT.store(0, Ordering::Relaxed);
                RAW.store(0, Ordering::Relaxed);
                BAD.store(false, Ordering::Relaxed);
                OWNED.store(true, Ordering::Release);
                lease.prepare_level(&mut bus, &mut source)
            }
        };
        report.error = match prepared {
            Ok(()) => events().err().unwrap_or(0),
            Err(e) => e as u8,
        };
    }
    // Stop the source before disabling the route. Preserve failures separately
    // from successful cleanup; a timeout must never become a passed IRQ test.
    report.last_register = bus.last_register;
    report.last_value = bus.last_value;
    if source.failed {
        report.last_register = polarity::ADDRESS as u32;
        report.last_value = u64::from(source.bus.last);
    }
    let _guard = crate::scheduler::InterruptGuard::new();
    gpu_write(0x28, 0);
    gpu_write(0x24, 0x100);
    report.source_masked = gpu_read(0x28) == 0 && gpu_read(0x2c) == 0;
    match lease.stop(&mut bus) {
        Ok(()) => report.route_restored = true,
        Err(e) => {
            report.restore_error = e as u8;
            report.last_register = bus.last_register;
            report.last_value = bus.last_value;
        }
    }
    // Restoring the inherited polarity can reassert a level-pending bit. It
    // is permitted only after successful SPI disable/EOI/route restoration;
    // that disabled pending bit is never injected into the CPU or hidden.
    if report.route_restored {
        match source.polarity.restore(&mut source.bus) {
            Ok(()) => report.polarity_restored = true,
            Err(e) => {
                report.restore_error = e as u8;
                report.last_register = polarity::ADDRESS as u32;
                report.last_value = u64::from(source.bus.last);
            }
        }
    }
    report.polarity_before = source.polarity.before();
    report.polarity_configured = source.polarity.configured();
    OWNED.store(false, Ordering::Release);
    report.count = COUNT.load(Ordering::Acquire);
    report.raw = RAW.load(Ordering::Relaxed);
    let safe = report.source_masked && report.route_restored && report.polarity_restored;
    super::trace::record(0x260, u64::from(report.code()), 2);
    super::trace::record(0x261, u64::from(report.last_register), report.last_value);
    super::trace::record(0x262, u64::from(INTID), u64::from(report.raw));
    if let Some(s) = report.before {
        super::trace::record(0x263, u64::from(s.control), u64::from(s.group));
        super::trace::record(0x264, u64::from(s.enabled), u64::from(s.active));
        super::trace::record(0x265, u64::from(s.pending), s.route);
    }
    if let (Some(before), Some(configured)) = (report.polarity_before, report.polarity_configured) {
        super::trace::record(0x266, u64::from(before), u64::from(configured));
        super::trace::record(
            0x267,
            polarity::ADDRESS as u64,
            u64::from(report.polarity_restored),
        );
    }
    unsafe {
        REPORT = Some(report);
    }
    safe
}
