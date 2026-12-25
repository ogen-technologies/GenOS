use core::{
    arch::asm,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};
use gen_hal::ConsoleDevice;
use ogen_t40_port::{
    uart,
    watchdog::{self, Registers, Watchdog},
};
mod backlight;
mod battery;
pub mod boot_guard;
pub mod boot_mode;
pub mod calibration_view;
pub(super) mod charge_service;
pub(super) mod charge_trial;
pub(super) mod charger_bus;
pub(super) mod charger_read;
pub mod dependencies;
pub mod display;
pub mod display_irq;
pub mod display_path;
pub mod display_stream;
pub mod display_update;
pub mod entropy;
pub mod gic;
pub mod gpu;
pub mod gpu_dma;
pub mod gpu_events;
pub mod gpu_fault;
pub mod gpu_identity;
pub mod gpu_irq;
pub mod gpu_job_irq;
pub mod gpu_memory;
pub mod gpu_reset;
pub mod gpu_scanout;
pub mod gpu_shader;
pub mod input;
pub mod input_survey;
pub mod native_scene;
#[cfg(feature = "development-installation")]
pub mod owned_volume;
mod pmic_owner;
pub mod power;
pub(super) mod power_bus;
pub(super) mod power_read;
pub(super) mod power_sampler;
pub(super) mod recovery_trial;
pub(super) mod runtime_trial;
mod scanout_observation;
pub mod spi_route;
pub mod status;
pub mod storage_layout;
pub mod storage_survey;
#[cfg(not(feature = "development-installation"))]
pub mod storage_volume;
#[cfg(not(feature = "development-installation"))]
pub mod storage_write;
pub(super) mod system_charge;
pub mod trace;
pub mod usb_diag;
#[used]
static LIFETIME: &[u8] = if cfg!(all(
    feature = "development-installation",
    not(feature = "device-enrollment")
)) {
    b"OGEN_NATIVE_PERSISTENT_LIFETIME_V1"
} else {
    b"OGEN_NATIVE_BOUNDED_LIFETIME_V1"
};
pub struct Console;
static mut WATCHDOG: Option<Watchdog> = None;
static READY: AtomicBool = AtomicBool::new(false);
static SECOND: AtomicU64 = AtomicU64::new(u64::MAX);
pub struct Rgu;
impl Registers for Rgu {
    fn read(&mut self, offset: u16) -> Result<u32, watchdog::Error> {
        if !matches!(offset, watchdog::MODE | watchdog::LENGTH | watchdog::STATUS) {
            return Err(watchdog::Error::Transport);
        }
        Ok(
            unsafe {
                crate::arch::aarch64::mmio::read32(watchdog::BASE as usize + offset as usize)
            },
        )
    }
    fn write(&mut self, offset: u16, value: u32) -> Result<(), watchdog::Error> {
        if (offset, value) != (watchdog::RESTART, watchdog::RELOAD_KEY) {
            return Err(watchdog::Error::Transport);
        }
        unsafe {
            crate::arch::aarch64::mmio::write32(watchdog::BASE as usize + offset as usize, value);
        }
        crate::arch::aarch64::mmio::barrier();
        Ok(())
    }
}
pub fn start_watchdog() -> Result<(), &'static str> {
    let value =
        Watchdog::start(&mut Rgu, super::ticks(), super::HZ).map_err(|_| "watchdog handoff")?;
    if boot_guard::ENABLED && !value.snapshot().autonomous_reset() {
        return Err("autonomous recovery watchdog unavailable");
    }
    if (recovery_trial::ENABLED || runtime_trial::RELEASE_CAPABLE)
        && !value.snapshot().recovery_trial_timer()
    {
        return Err("recovery trial watchdog period unavailable");
    }
    unsafe {
        WATCHDOG = Some(value);
    }
    Ok(())
}
pub(super) fn watchdog_snapshot() -> Option<watchdog::Snapshot> {
    let _interrupts = crate::scheduler::InterruptGuard::new();
    let pointer = &raw const WATCHDOG;
    unsafe { (&*pointer).as_ref().map(Watchdog::snapshot) }
}
pub fn feed() {
    let _interrupts = crate::scheduler::InterruptGuard::new();
    // Sole boot/service CPU, with preemption excluded during the short update.
    let pointer = &raw mut WATCHDOG;
    let value = unsafe { (&mut *pointer).as_mut().expect("watchdog owner") };
    value
        .poll(&mut Rgu, super::ticks())
        .expect("inherited watchdog changed");
}
pub fn progress(elapsed: u64) {
    core::hint::black_box(LIFETIME);
    feed();
    match boot_guard::progress() {
        Ok(true) => system_charge::progress(),
        Ok(false) => {}
        Err(error) => {
            trace::record(0x4e1, error as u64 + 1, elapsed);
            reset_to_fastboot();
        }
    }
    status::poll();
    if runtime_trial::extended() && elapsed >= super::HZ * runtime_trial::boot_limit_seconds() {
        trace::record(0x498, 2, elapsed);
        reset_to_fastboot();
    }
    if !READY.swap(true, Ordering::AcqRel) {
        trace::record(0x94, gic::interrupt_count(), elapsed);
    }
    let second = elapsed / super::HZ;
    if SECOND.swap(second, Ordering::Relaxed) != second {
        trace::record(0x31, second, display::presentations());
    }
    if !cfg!(all(
        feature = "development-installation",
        not(feature = "device-enrollment")
    )) && elapsed >= super::HZ * super::PREVIEW_SECONDS
    {
        if runtime_trial::enabled() {
            // An expired qualification never leaves a live charger waiting
            // for its 40-second watchdog to restore higher default limits.
            boot_mode::prepare_fault_return();
        }
        input_survey::finish();
        trace::record(0x97, elapsed, gic::interrupt_count());
        reset_to_fastboot();
    }
}
pub fn reset_to_fastboot() -> ! {
    usb_diag::reset_report();
    if boot_guard::finish_trial() {
        boot_mode::prepare_return();
    }
    unsafe {
        asm!("msr daifset, #0xf","msr cntp_ctl_el0, xzr","dsb sy","smc #0",inout("x0")0x84000009u64=>_,out("x1")_,out("x2")_,out("x3")_,options(nostack));
    }
    loop {
        unsafe {
            asm!("wfe", options(nomem, nostack));
        }
    }
}
struct Uart;
impl uart::Registers for Uart {
    fn read(&mut self, offset: u16) -> Result<u32, uart::Error> {
        if !matches!(offset, 0xc | 0x14) {
            return Err(uart::Error::Transport);
        }
        Ok(unsafe { core::ptr::read_volatile((0x11002000 + offset as usize) as *const u32) })
    }
    fn write(&mut self, offset: u16, value: u32) -> Result<(), uart::Error> {
        if offset != 0 || value > 255 {
            return Err(uart::Error::Transport);
        }
        unsafe {
            core::ptr::write_volatile(0x11002000 as *mut u32, value);
        }
        Ok(())
    }
}
impl ConsoleDevice for Console {
    unsafe fn init() {}
    fn put(byte: u8) {
        let _ = uart::transmit(&mut Uart, byte, 16);
    }
    fn get() -> Option<u8> {
        None
    }
}
