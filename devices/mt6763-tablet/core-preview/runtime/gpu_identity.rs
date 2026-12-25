//! Isolated cold GPU identity lease. Optional reset probe has a separate writer.
use ogen_t40_port::{
    gpu::{
        Snapshot,
        power::{self, Access, Register},
    },
    pwrap::{self, Field, GpuRail, Reader},
};

pub const ENABLED: bool = match option_env!("OGEN_T40_GPU_IDENTITY") {
    Some(v) => v.len() == 1 && v.as_bytes()[0] == b'1',
    None => false,
};
#[used]
static MODE: &[u8] = if ENABLED {
    b"OGEN_NATIVE_GPU_ID_POWER_LEASE_V1"
} else {
    b"OGEN_NATIVE_GPU_ID_DISABLED_V1"
};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    pub identity: Option<[u32; 8]>,
    pub requested: [Option<u16>; 2],
    pub failure: u8,
    pub closed: bool,
    pub rail_restored: bool,
    pub close_failure: Option<power::Error>,
    pub rail_failure: Option<pwrap::Error>,
    pub close_register: Option<Register>,
    pub close_value: u32,
}
impl Report {
    // v2: operation error / close error / rail error / completion bits.
    // Full success is 00000003, not the ambiguous all-zero v1 receipt.
    pub fn status_code(self) -> u32 {
        (u32::from(self.failure) << 24)
            | (self.close_failure.map_or(0, |e| e as u32 + 1) << 16)
            | (self.rail_failure.map_or(0, |e| e as u32 + 1) << 8)
            | (u32::from(self.closed) << 1)
            | u32::from(self.rail_restored)
    }
}
static mut REPORT: Option<Report> = None;
pub fn snapshot() -> Option<Report> {
    if !ENABLED {
        return None;
    }
    let _guard = crate::scheduler::InterruptGuard::new();
    unsafe { REPORT }
}
pub fn marker() {
    core::hint::black_box(MODE);
}
#[derive(Default)]
struct Bus {
    last_register: Option<Register>,
    last_value: u32,
}
impl power::Registers for Bus {
    fn read(&mut self, r: Register) -> Result<u32, power::Error> {
        let value = unsafe { crate::arch::aarch64::mmio::read32(r.address()) };
        self.last_register = Some(r);
        self.last_value = value;
        Ok(value)
    }
    fn write(&mut self, r: Register, value: u32) -> Result<(), power::Error> {
        if !r.writable() {
            return Err(power::Error::Transport);
        }
        if (matches!(
            r,
            Register::GateSet | Register::GateClear | Register::ClockReset
        ) && value != 0x400)
            || (matches!(r, Register::BusSet | Register::BusClear) && value != 0x600000)
            || (matches!(r, Register::BusSetSecond | Register::BusClearSecond) && value != 0x380000)
            || (r == Register::ShutdownControl && value & 1 != 0)
            || (r == Register::BusClockControl && value & (1 << 17) == 0)
            || (r == Register::IdleSelect && value & 0xff != 3)
        {
            return Err(power::Error::Transport);
        }
        unsafe {
            crate::arch::aarch64::mmio::write32(r.address(), value);
        }
        crate::arch::aarch64::mmio::barrier();
        self.last_register = Some(r);
        self.last_value = value;
        Ok(())
    }
}
struct Pmic;
impl pwrap::Registers for Pmic {
    fn read(&mut self, offset: u16) -> Result<u32, pwrap::Error> {
        if offset != pwrap::STATUS {
            return Err(pwrap::Error::Transport);
        }
        Ok(unsafe { crate::arch::aarch64::mmio::read32(0x1000d000 + usize::from(offset)) })
    }
    fn write(&mut self, offset: u16, value: u32) -> Result<(), pwrap::Error> {
        let read = offset == pwrap::COMMAND
            && [
                8u32, 0x1146, 0x1162, 0x1160, 0x118a, 0xb86, 0xba2, 0xba0, 0xba8,
            ]
            .into_iter()
            .any(|a| value == (a >> 1) << 16);
        let enable = offset == pwrap::COMMAND && (value == 0x88a30001 || value == 0x88a30000);
        if !(read || enable || offset == pwrap::CLEAR_VALID && value == 1) {
            return Err(pwrap::Error::Transport);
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
impl power::Counter for Clock {
    fn now(&mut self) -> u64 {
        pwrap::Counter::now(self)
    }
}

/// Preserve the electrical lease for the entire native scene preview. GPU
/// retirement alone does not authorize cutting the domain or restoring a rail.
pub(super) struct ScenePower {
    domain: Option<Access>,
    rail: GpuRail,
    retirement: Option<power::Retirement>,
    closed: Option<power::Closed>,
    restored: bool,
    pmic: Option<super::pmic_owner::Lease>,
}

impl ScenePower {
    pub(super) fn open(before: Snapshot) -> Result<Self, &'static str> {
        if !super::native_scene::ENABLED || !before.identity_clock_point() {
            return Err("scene GPU clock point");
        }
        let hz = super::super::HZ;
        let mut domain = Access::new();
        let mut rail = GpuRail::new();
        rail.enable(&mut Pmic, &mut Clock, hz)
            .map_err(|_| "scene GPU rail")?;
        let id = domain
            .identify(&mut Bus::default(), &mut Clock, hz, &rail)
            .map_err(|_| "scene GPU domain")?;
        if id[0] != 0x60a00002 || super::gpu_reset::reset(&mut domain).code() != 3 {
            return Err("scene GPU reset");
        }
        Ok(Self {
            domain: Some(domain),
            rail,
            retirement: None,
            closed: None,
            restored: false,
            pmic: None,
        })
    }

    /// Advance a single electrical retirement step after DMA/AS retirement.
    /// No domain wait or PMIC transaction can spin inside the UI cadence.
    pub(super) fn poll_close(&mut self) -> Result<bool, &'static str> {
        if self.restored {
            return Ok(true);
        }
        let now = super::super::ticks();
        if self.closed.is_none() {
            if self.retirement.is_none() {
                self.retirement = Some(
                    self.domain
                        .take()
                        .ok_or("scene GPU lease")?
                        .begin_retirement(super::super::HZ, now)
                        .map_err(|_| "scene GPU retirement precondition")?,
                );
            }
            self.closed = self
                .retirement
                .as_mut()
                .ok_or("scene GPU retirement")?
                .poll(&mut Bus::default(), now)
                .map_err(|_| "scene GPU domain close")?;
            return Ok(false);
        }
        if self.pmic.is_none() {
            let Some(lease) = super::pmic_owner::take() else {
                return Ok(false);
            };
            self.pmic = Some(lease);
        }
        self.restored = self
            .rail
            .poll_restore(
                &mut Pmic,
                now,
                self.closed.as_ref().ok_or("scene GPU off proof")?,
            )
            .map_err(|_| "scene GPU rail restore")?;
        if self.restored {
            self.pmic = None;
        }
        Ok(self.restored)
    }
    pub(super) const fn restored(&self) -> bool {
        self.restored
    }
}
pub fn run(before: Snapshot) {
    if !ENABLED {
        return;
    }
    let hz = super::super::HZ;
    let mut report = Report {
        identity: None,
        requested: [None; 2],
        failure: 0,
        closed: false,
        rail_restored: false,
        close_failure: None,
        rail_failure: None,
        close_register: None,
        close_value: 0,
    };
    let mut bus = Bus::default();
    let mut access = Access::new();
    let mut rail = GpuRail::new();
    let mut reader = Reader::default();
    let mut may_close = true;
    for (i, field) in [Field::GpuSramRequestedVoltage, Field::VprocRequestedVoltage]
        .into_iter()
        .enumerate()
    {
        report.requested[i] = reader.read(&mut Pmic, &mut Clock, hz, field).ok();
    }
    super::trace::record(0x200, 1, 0);
    if !before.identity_clock_point() {
        report.failure = 1;
    } else {
        match rail.enable(&mut Pmic, &mut Clock, hz) {
            Err(e) => report.failure = 0x10 + e as u8,
            Ok(()) => {
                super::trace::record(0x200, 2, 0);
                match access.identify(&mut bus, &mut Clock, hz, &rail) {
                    Ok(words) => {
                        report.identity = Some(words);
                        super::gpu_reset::run(&mut access);
                        if super::gpu_irq::ENABLED
                            && super::gpu_reset::snapshot().is_some_and(|r| r.code() == 3)
                        {
                            may_close = super::gpu_irq::run();
                            if may_close && super::gpu_memory::ENABLED {
                                may_close = super::gpu_memory::run();
                                if may_close && super::gpu_dma::ENABLED {
                                    may_close = super::gpu_dma::run();
                                }
                            }
                        }
                    }
                    Err(e) => report.failure = 0x20 + e as u8,
                }
            }
        }
    }
    // A failed close never authorizes cutting the rail. The already-armed
    // Fastboot reset is the recovery path for an uncertain partial domain.
    match if may_close {
        access.close(&mut bus, &mut Clock, hz)
    } else {
        Err(power::Error::Precondition)
    } {
        Ok(closed) => {
            report.closed = true;
            match rail.restore(&mut Pmic, &mut Clock, hz, &closed) {
                Ok(()) => report.rail_restored = true,
                Err(e) => report.rail_failure = Some(e),
            }
        }
        Err(e) => {
            report.close_failure = Some(e);
            report.close_register = bus.last_register;
            report.close_value = bus.last_value;
        }
    }
    if let Some(words) = report.identity {
        for (i, value) in words.into_iter().enumerate() {
            super::trace::record(0x210 + i as u32, u64::from(value), 0);
        }
    }
    super::trace::record(
        0x220,
        u64::from(report.failure),
        u64::from(report.closed) | (u64::from(report.rail_restored) << 1),
    );
    super::trace::record(0x221, u64::from(report.status_code()), 2);
    super::trace::record(
        0x222,
        report.close_register.map_or(0, |r| r.address() as u64),
        u64::from(report.close_value),
    );
    unsafe {
        REPORT = Some(report);
    }
}
