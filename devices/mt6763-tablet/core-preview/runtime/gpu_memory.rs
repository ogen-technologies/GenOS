//! One boot-only GPU address-space trial. The private CPU mapping is NC and XN.
use gen_boot::Region;
use ogen_t40_port::gpu::{
    arena::{self, Arena, EmptyRoot, Memory},
    memory::{self, Register, Report},
    power::Counter,
};
pub const ENABLED: bool = match option_env!("OGEN_T40_GPU_MEMORY") {
    Some(v) => v.len() == 1 && v.as_bytes()[0] == b'1',
    None => false,
};
#[used]
static MODE: &[u8] = if ENABLED {
    b"OGEN_NATIVE_GPU_EMPTY_AS_PROBE_V1"
} else {
    b"OGEN_NATIVE_GPU_MEMORY_DISABLED_V1"
};
static mut CLAIM: Option<Arena> = None;
static mut REPORT: Option<Report> = None;
pub fn marker() {
    core::hint::black_box(MODE);
}
/// Called during BSP handoff validation, before mapping the reservation.
pub fn reserve(
    owner: Region,
    occupied: impl IntoIterator<Item = Region>,
) -> Result<(), &'static str> {
    if ENABLED {
        let claim =
            Arena::claim(owner, occupied).map_err(|_| "GPU arena conflicts with firmware or OS")?;
        unsafe {
            CLAIM = Some(claim);
        }
    }
    Ok(())
}
pub(super) struct Ram<const BASE: u64, const WORDS: usize>;
impl<const BASE: u64, const WORDS: usize> Memory for Ram<BASE, WORDS> {
    fn base(&self) -> u64 {
        BASE
    }
    fn words(&self) -> usize {
        WORDS
    }
    fn read(&mut self, index: usize) -> Result<u64, arena::Error> {
        if index >= WORDS {
            return Err(arena::Error::Bounds);
        }
        Ok(unsafe { core::ptr::read_volatile((BASE as usize + index * 8) as *const u64) })
    }
    fn write(&mut self, index: usize, value: u64) -> Result<(), arena::Error> {
        if index >= WORDS {
            return Err(arena::Error::Bounds);
        }
        unsafe {
            core::ptr::write_volatile((BASE as usize + index * 8) as *mut u64, value);
        }
        Ok(())
    }
    fn publish(&mut self) {
        crate::arch::aarch64::mmio::barrier();
    }
}
struct Bus;
impl memory::Registers for Bus {
    fn read(&mut self, r: Register) -> Result<u32, memory::Error> {
        if !ENABLED {
            return Err(memory::Error::Precondition);
        }
        Ok(unsafe { crate::arch::aarch64::mmio::read32(r.address()) })
    }
    fn write(&mut self, r: Register, value: u32) -> Result<(), memory::Error> {
        if !ENABLED || !r.permits_write(value) {
            return Err(memory::Error::Precondition);
        }
        unsafe {
            crate::arch::aarch64::mmio::write32(r.address(), value);
        }
        crate::arch::aarch64::mmio::barrier();
        Ok(())
    }
}
pub(super) struct Clock;
impl Counter for Clock {
    fn now(&mut self) -> u64 {
        super::feed();
        super::super::ticks()
    }
}
pub fn run() -> bool {
    if !ENABLED {
        return true;
    }
    let mut report = Report::denied();
    // Neither a caller nor image metadata alone can bypass the cold reset/IRQ
    // sequence or recreate a consumed physical reservation in this boot.
    if super::gpu_irq::snapshot().is_some_and(|r| r.code() == 0x203) {
        let claim = {
            let _guard = crate::scheduler::InterruptGuard::new();
            unsafe { core::ptr::replace(&raw mut CLAIM, None) }
        };
        if let Some(claim) = claim {
            let mut ram = Ram::<{ arena::BASE }, { arena::WORDS }>;
            match EmptyRoot::prepare(claim, &mut ram) {
                Ok(mut root) => {
                    report = memory::run(&mut Bus, &mut Clock, &mut root, super::super::HZ)
                }
                Err(_) => report.error = Some(memory::Error::Memory),
            }
        }
    }
    super::trace::record(0x270, u64::from(report.code()), 1);
    super::trace::record(
        0x271,
        report.last_register.map_or(0, |r| r.address() as u64),
        u64::from(report.last_value),
    );
    super::trace::record(
        0x272,
        arena::BASE + arena::ROOT_OFFSET as u64,
        arena::BYTES as u64,
    );
    super::trace::record(
        0x273,
        u64::from(report.coherency_features),
        u64::from(report.coherency_enable),
    );
    super::trace::record(0x274, report.phase as u64, report.close_phase as u64);
    super::trace::record(
        0x275,
        u64::from(report.initial_transtab),
        u64::from(report.initial_transcfg),
    );
    unsafe {
        REPORT = Some(report);
    }
    report.safe_to_close()
}
pub fn snapshot() -> Option<Report> {
    if !ENABLED {
        return None;
    }
    let _guard = crate::scheduler::InterruptGuard::new();
    unsafe { REPORT }
}
