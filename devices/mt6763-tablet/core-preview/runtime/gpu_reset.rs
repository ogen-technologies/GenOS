//! Boot-only control qualification, separate from identity and production UI.
use ogen_t40_port::gpu::{
    control::{self, Register, Report},
    power::{Access, Counter},
};

pub const ENABLED: bool = match option_env!("OGEN_T40_GPU_RESET") {
    Some(v) => v.len() == 1 && v.as_bytes()[0] == b'1',
    None => false,
};
#[used]
static MODE: &[u8] = if ENABLED {
    b"OGEN_NATIVE_GPU_RESET_PROBE_V1"
} else {
    b"OGEN_NATIVE_GPU_RESET_DISABLED_V1"
};
static mut REPORT: Option<Report> = None;
pub fn marker() {
    core::hint::black_box(MODE);
}
struct Bus;
impl control::Registers for Bus {
    fn read(&mut self, r: Register) -> Result<u32, control::Error> {
        if !ENABLED && !super::native_scene::ENABLED {
            return Err(control::Error::Precondition);
        }
        Ok(unsafe { crate::arch::aarch64::mmio::read32(r.address()) })
    }
    fn write(&mut self, r: Register, value: u32) -> Result<(), control::Error> {
        if !(ENABLED || super::native_scene::ENABLED) || !r.permits_write(value) {
            return Err(control::Error::Precondition);
        }
        unsafe {
            crate::arch::aarch64::mmio::write32(r.address(), value);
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
pub fn run(access: &mut Access) {
    if !ENABLED {
        return;
    }
    let report = reset(access);
    super::trace::record(0x230, u64::from(report.code()), 1);
    super::trace::record(
        0x231,
        report.last_register.map_or(0, |r| r.address() as u64),
        u64::from(report.last_value),
    );
    if let Some(words) = report.properties {
        // Pair capability words to preserve the existing 128-record boot budget.
        for (i, pair) in words.chunks(2).enumerate() {
            super::trace::record(
                0x240 + i as u32,
                u64::from(pair[0]),
                pair.get(1).copied().map_or(0, u64::from),
            );
        }
    }
    unsafe {
        REPORT = Some(report);
    }
}
pub(super) fn reset(access: &mut Access) -> Report {
    access.reset_probe(&mut Bus, &mut Clock, super::super::HZ)
}
pub fn snapshot() -> Option<Report> {
    if !ENABLED {
        return None;
    }
    let _guard = crate::scheduler::InterruptGuard::new();
    unsafe { REPORT }
}
