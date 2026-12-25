//! Optional factory return route. No RTC write in the default preview.
use core::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use ogen_t40_port::pwrap::{self, BootMode, Error};
static ATTEMPT: AtomicU8 = AtomicU8::new(0);
static ARMED: AtomicBool = AtomicBool::new(false);
static CHARGE_ONLY: AtomicBool = AtomicBool::new(false);
#[used]
static CHARGE_MODE: &[u8] = if super::system_charge::ENABLED {
    b"OGEN_NATIVE_CHARGE_ONLY_V1"
} else {
    b"OGEN_NATIVE_CHARGE_ONLY_DISABLED_V1"
};
pub fn charge_only() -> bool {
    CHARGE_ONLY.load(Ordering::Acquire)
}
pub fn enter_charge_only() {
    CHARGE_ONLY.store(true, Ordering::Release);
    super::trace::record(0x4d1, 1, super::super::ticks());
}
pub fn capture(tree: &gen_boot::fdt::Fdt<'_>) -> Result<(), &'static str> {
    core::hint::black_box(CHARGE_MODE);
    if !super::system_charge::ENABLED {
        return Ok(());
    }
    let mode = ogen_t40_port::boot::charge_only_tag(
        tree.required("/chosen", "atag,boot")
            .map_err(|_| "missing firmware boot mode")?,
    )
    .map_err(|_| "unsupported firmware boot mode")?;
    CHARGE_ONLY.store(mode, Ordering::Release);
    super::trace::record(0x4d0, u64::from(mode), 0);
    Ok(())
}
pub fn return_armed() -> bool {
    ARMED.load(Ordering::Acquire)
}
/// Boot protection is Recovery for the resident driver and its full-runtime
/// trial; isolated probes retain their early Fastboot route. Configuration is
/// checked before mapped_boot, while the actual latch is checked afterwards.
pub fn protected_boot_configured() -> bool {
    super::boot_guard::ENABLED
        || (option_env!("OGEN_T40_ARM_FASTBOOT_EARLY") == Some("1")
            && option_env!("OGEN_T40_RETURN_FASTBOOT") == Some("1"))
}
pub fn protected_boot_armed() -> bool {
    if super::boot_guard::ENABLED {
        super::boot_guard::armed()
    } else {
        return_armed()
    }
}
#[used]
static EARLY: &[u8] = if match option_env!("OGEN_T40_ARM_FASTBOOT_EARLY") {
    Some(v) => v.len() == 1 && v.as_bytes()[0] == b'1',
    None => false,
} {
    b"OGEN_NATIVE_FASTBOOT_EARLY_ARM_V1"
} else {
    b"OGEN_NATIVE_FASTBOOT_LATE_ARM_V1"
};
#[used]
static MODE: &[u8] = if match option_env!("OGEN_T40_RETURN_FASTBOOT") {
    Some(v) => v.len() == 1 && v.as_bytes()[0] == b'1',
    None => false,
} {
    b"OGEN_NATIVE_FASTBOOT_RETURN_ENABLED_V1"
} else {
    b"OGEN_NATIVE_FASTBOOT_RETURN_DISABLED_V1"
};
struct Rtc {
    argument: u32,
    original: Option<u16>,
    written: bool,
    triggered: bool,
}
impl pwrap::Registers for Rtc {
    fn read(&mut self, offset: u16) -> Result<u32, Error> {
        if offset != pwrap::STATUS {
            return Err(Error::Transport);
        }
        let value = unsafe { crate::arch::aarch64::mmio::read32(0x1000d000 + usize::from(offset)) };
        if self.argument == (0xa34 >> 1) << 16 && value >> 16 & 7 == 6 {
            self.original = Some(value as u16);
        }
        Ok(value)
    }
    fn write(&mut self, offset: u16, value: u32) -> Result<(), Error> {
        let read = offset == pwrap::COMMAND
            && value >> 31 == 0
            && [8u32, 0xa08, 0xa34]
                .iter()
                .any(|a| value == (*a >> 1) << 16);
        let flag = offset == pwrap::COMMAND
            && !self.written
            && self
                .original
                .is_some_and(|v| value == (1 << 31) | ((0xa34 >> 1) << 16) | u32::from(v | 0x2000));
        let trigger = offset == pwrap::COMMAND
            && self.written
            && !self.triggered
            && value == (1 << 31) | ((0xa42 >> 1) << 16) | 1;
        if !(read || flag || trigger || (offset == pwrap::CLEAR_VALID && value == 1)) {
            return Err(Error::Transport);
        }
        if flag {
            self.written = true;
        }
        if trigger {
            self.triggered = true;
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
impl pwrap::Counter for Clock {
    fn now(&mut self) -> u64 {
        super::feed();
        super::super::ticks()
    }
}
pub fn prepare_return() {
    core::hint::black_box(MODE);
    core::hint::black_box(EARLY);
    if option_env!("OGEN_T40_RETURN_FASTBOOT") != Some("1") {
        return;
    }
    arm();
}
/// Resident charger failure only. Do not acquire a quarantined WACS channel
/// or turn a failed transfer into another attempt. Firmware reset remains the
/// fallback if the RTC channel itself is unavailable.
pub(in super::super) fn prepare_fault_return() {
    if super::system_charge::ENABLED && !super::boot_guard::ENABLED {
        arm();
    }
}
fn arm() {
    let Some(_lease) = super::pmic_owner::take() else {
        return;
    };
    let _guard = crate::scheduler::InterruptGuard::new();
    // Normal-boot previews arm the next reset before UI initialization. The
    // terminal callback must never retry an uncertain RTC transaction.
    if ATTEMPT.swap(1, Ordering::Relaxed) != 0 {
        return;
    }
    super::trace::record(0x190, 0, 0);
    let mut rtc = Rtc {
        argument: 0,
        original: None,
        written: false,
        triggered: false,
    };
    let result = BootMode::default().request_fastboot(&mut rtc, &mut Clock, super::super::HZ);
    ARMED.store(result.is_ok(), Ordering::Release);
    super::trace::record(
        0x190,
        u64::from(result.is_ok()),
        result.err().map_or(0, |e| e as u64 + 1),
    );
}
