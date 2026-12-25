//! Native Rust USB host: xHCI, boot HID, USB2 hubs, BOT/SCSI dedicated volume.
//! Mutable controller state has one CPU0 owner; ISR only acknowledges MMIO.
//! Payloads never point into a caller/app/stack. Faulted DMA is quarantined.
mod controller;
mod dma;
#[cfg(feature = "pc-external-selftest")]
pub mod fixture;
pub mod protocol;
mod storage;
pub mod wire;
use controller::Controller;
use core::{
    cell::UnsafeCell,
    sync::atomic::{AtomicBool, AtomicU8, Ordering},
};
use gen_hal::{InputDevice, InputEvent, InputSample, InterruptController};

/// Hardware identity is supplied by the BSP, never selected from an app or UI.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HostPolicy {
    pub bus: u8,
    pub slot: u8,
    pub function: u8,
    pub vendor: u16,
    pub device: u16,
    pub dma: gen_hal::Region,
    pub vector: u8,
}
impl HostPolicy {
    fn validate(self) -> Result<Self, &'static str> {
        if self.slot > 31
            || self.function > 7
            || matches!(self.vendor, 0 | 0xffff)
            || self.device == 0xffff
            || self.dma.size != 16 * 1024 * 1024
            || self.dma.start == 0
            || !self.dma.start.is_multiple_of(65536)
            || self.dma.end().is_none()
            || !(32..=254).contains(&self.vector)
        {
            return Err("USB PCI host policy");
        }
        Ok(self)
    }
}
pub use storage::{Block, VolumePolicy};

struct Owner(UnsafeCell<Option<Controller>>);
// SAFETY: this BSP admits onlyCPU0; the acquire/release gate forbids aliases
// across preemptible Background IO and input collection. IRQ never borrows it.
unsafe impl Sync for Owner {}
static OWNER: Owner = Owner(UnsafeCell::new(None));
static BUSY: AtomicBool = AtomicBool::new(false);
static ATTEMPTED: AtomicBool = AtomicBool::new(false);
static INPUT_CAPABILITIES: AtomicU8 = AtomicU8::new(0);
struct Guard;
impl Guard {
    fn acquire() -> Option<Self> {
        BUSY.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .ok()
            .map(|_| Self)
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        BUSY.store(false, Ordering::Release)
    }
}
fn with_controller<T>(f: impl FnOnce(&mut Controller) -> T) -> Option<T> {
    let _guard = Guard::acquire()?;
    // The reference cannot escape this callback's lifetime. Never held by ISR.
    unsafe { (*OWNER.0.get()).as_mut().map(f) }
}
/// BSP initialization, once after fixed DMA pages and early clock are ready.
pub fn init(host: HostPolicy, width: u32, height: u32) -> Result<(), &'static str> {
    let host = host.validate()?;
    let _guard = Guard::acquire().ok_or("USB owner busy")?;
    if let Some(owner) = unsafe { (*OWNER.0.get()).as_ref() } {
        return if owner.matches(host, width, height) {
            Ok(())
        } else {
            Err("USB owner belongs to another BSP policy")
        };
    }
    if ATTEMPTED.swap(true, Ordering::AcqRel) {
        return Err("USB controller epoch already retired");
    }
    let owner = Controller::init(host, width, height)?;
    let caps = if owner.keyboard {
        gen_app_contract::INPUT_KEYBOARD
    } else {
        0
    } | if owner.mouse {
        gen_app_contract::INPUT_POINTER
    } else {
        0
    };
    INPUT_CAPABILITIES.store(caps, Ordering::Release);
    unsafe { *OWNER.0.get() = Some(owner) };
    Ok(())
}
pub fn input_capabilities() -> u8 {
    INPUT_CAPABILITIES.load(Ordering::Acquire)
}
pub fn interrupt(vector: u32) -> bool {
    controller::interrupt(vector)
}
/// Explicit cancellation/retirement outside IRQ/render. No automatic remount.
pub fn retire() -> bool {
    INPUT_CAPABILITIES.store(0, Ordering::Release);
    with_controller(Controller::retire).unwrap_or(false)
}
pub struct Inputs;
impl Inputs {
    pub fn new(host: HostPolicy, width: u32, height: u32) -> Result<Self, &'static str> {
        init(host, width, height)?;
        if input_capabilities() == 0 {
            return Err("USB boot HID absent");
        }
        Ok(Self)
    }
}
impl InputDevice for Inputs {
    unsafe fn init() -> Result<Self, &'static str> {
        if input_capabilities() == 0 {
            return Err("BSP must initializeUSB with its admitted pointer geometry");
        }
        Ok(Self)
    }
    fn enable_interrupts<C: InterruptController>(&mut self) -> Result<(), &'static str> {
        C::enable_spi(
            u32::from(controller::irq_vector().ok_or("USB IRQ route unavailable")?),
            true,
        )
    }
    fn interrupt(irq: u32) -> bool {
        interrupt(irq)
    }
    fn poll(&mut self) -> Option<InputEvent> {
        self.poll_sample().map(|s| s.event)
    }
    fn poll_sample(&mut self) -> Option<InputSample> {
        with_controller(Controller::take_input).flatten()
    }
}
