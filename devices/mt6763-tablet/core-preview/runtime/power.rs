//! Board-local power key sampling and PMIC supply control. No application or
//! policy authority lives here; the supervisor performs durable quiescence first.
use core::sync::atomic::{AtomicBool, Ordering};
use gen_hal::{SystemButton, input::PowerButton};
use gen_system::power::{Action, Failure};
use ogen_t40_port::pwrap::{self, Counter, Error, Field, PowerError, PowerOff, Reader};
static ATTEMPTED: AtomicBool = AtomicBool::new(false);
#[used]
static MODE: &[u8] = if super::runtime_trial::ENABLED
    || cfg!(all(
        feature = "development-installation",
        not(feature = "device-enrollment")
    )) {
    b"OGEN_NATIVE_SYSTEM_POWER_ENABLED_V1"
} else {
    b"OGEN_NATIVE_SYSTEM_POWER_DISABLED_V1"
};
pub fn initialize() {
    // Keep the explicit disabled contract in diagnostic/enrollment executables,
    // even when their hardware power implementation is eliminated by LTO.
    core::hint::black_box(MODE);
}
struct Bus {
    argument: u32,
    hold: Option<u16>,
    step: u8,
    shutdown: bool,
}
impl Bus {
    fn new(shutdown: bool) -> Self {
        Self {
            argument: 0,
            hold: None,
            step: 0,
            shutdown,
        }
    }
}
impl pwrap::Registers for Bus {
    fn read(&mut self, offset: u16) -> Result<u32, Error> {
        if offset != pwrap::STATUS {
            return Err(Error::Transport);
        }
        let value = unsafe { crate::arch::aarch64::mmio::read32(0x1000d000 + usize::from(offset)) };
        if self.argument == ((0x346 >> 1) << 16) && value >> 16 & 7 == 6 {
            self.hold = Some(value as u16);
        }
        Ok(value)
    }
    fn write(&mut self, offset: u16, value: u32) -> Result<(), Error> {
        let read = offset == pwrap::COMMAND
            && [8u32, 0x26, 0x3c8, 0xa08, 0x346]
                .iter()
                .any(|a| value == (*a >> 1) << 16);
        let write = self.shutdown
            && offset == pwrap::COMMAND
            && match self.step {
                0 => value == (1 << 31) | ((0xa08 >> 1) << 16) | 0x4301,
                1 => value == (1 << 31) | ((0xa42 >> 1) << 16) | 1,
                2 => self
                    .hold
                    .is_some_and(|h| value == (1 << 31) | ((0x346 >> 1) << 16) | u32::from(h & !1)),
                _ => false,
            };
        if !(read || write || (offset == pwrap::CLEAR_VALID && value == 1)) {
            return Err(Error::Transport);
        }
        if write {
            self.step += 1;
            ATTEMPTED.store(true, Ordering::Relaxed);
        }
        if offset == pwrap::COMMAND {
            self.argument = value;
        }
        unsafe {
            crate::arch::aarch64::mmio::write32(0x1000d000 + usize::from(offset), value);
        }
        crate::arch::aarch64::mmio::barrier();
        Ok(())
    }
}
struct Clock;
impl Counter for Clock {
    fn now(&mut self) -> u64 {
        super::feed();
        super::super::ticks()
    }
}
struct Key {
    reader: Reader,
    button: PowerButton,
    identified: bool,
    failed: bool,
    next: u64,
}
static mut KEY: Option<Key> = None;
pub fn poll_button() -> Option<SystemButton> {
    if !super::runtime_trial::ENABLED
        && !cfg!(all(
            feature = "development-installation",
            not(feature = "device-enrollment")
        ))
    {
        return None;
    }
    let _lease = super::pmic_owner::take()?;
    let _guard = crate::scheduler::InterruptGuard::new();
    let slot = &raw mut KEY;
    let key = unsafe {
        (*slot).get_or_insert_with(|| Key {
            reader: Reader::default(),
            button: PowerButton::default(),
            identified: false,
            failed: false,
            next: 0,
        })
    };
    let now = super::super::ticks() / (super::super::HZ / 1000);
    if key.failed || now < key.next {
        return None;
    }
    key.next = now.saturating_add(32);
    let mut bus = Bus::new(false);
    let result = (|| {
        if !key.identified {
            if key
                .reader
                .read(&mut bus, &mut Clock, super::super::HZ, Field::ChipId)?
                != 0x5640
            {
                return Err(Error::Identity);
            }
            key.identified = true;
        }
        key.reader
            .read(&mut bus, &mut Clock, super::super::HZ, Field::PowerKey)
    })();
    match result {
        Ok(value) => key.button.sample(value & 2 == 0, now),
        Err(_) => {
            key.failed = true;
            key.button.cancel();
            None
        }
    }
}
pub fn transition(action: Action) -> Result<core::convert::Infallible, Failure> {
    let _lease = super::pmic_owner::take().ok_or(Failure::Firmware)?;
    let _guard = crate::scheduler::InterruptGuard::new();
    match action {
        Action::Restart => {
            let result: u64;
            unsafe {
                core::arch::asm!("dsb sy","smc #0",inout("x0")0x84000009u64=>result,
                in("x1")0u64,in("x2")0u64,in("x3")0u64,options(nostack));
            }
            let _ = result;
            Err(Failure::Firmware)
        }
        Action::Shutdown => {
            if ATTEMPTED.load(Ordering::Relaxed) {
                return Err(Failure::Firmware);
            }
            let mut off = PowerOff::default();
            match off.request(&mut Bus::new(true), &mut Clock, super::super::HZ) {
                Err(PowerError::ExternalPower) => return Err(Failure::ExternalPower),
                Err(_) => return Err(Failure::Firmware),
                Ok(()) => {}
            }
            // A failed supply transition must report an error, never turn into
            // a watchdog reboot or pretend that a black framebuffer is power-off.
            let start = super::super::ticks();
            for _ in 0..1_000_000 {
                if super::super::ticks().wrapping_sub(start) >= super::super::HZ * 2 {
                    break;
                }
                super::feed();
            }
            Err(Failure::Firmware)
        }
    }
}
