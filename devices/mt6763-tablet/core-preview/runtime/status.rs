//! Nonblocking cadence; slow PMIC observations never run for each rendered
//! frame. The architectural counter advances a verified UTC sample between RTC
//! refreshes. Voltage is not mislabeled as a fuel-gauge percentage.
use gen_hal::status::{ClockProblem, DeviceStatus};
use ogen_t40_port::pwrap::{self, Counter, Error, Field, Reader, telemetry};
#[used]
static MODE: &[u8] = if super::runtime_trial::ENABLED
    || cfg!(all(
        feature = "development-installation",
        not(feature = "device-enrollment")
    )) {
    b"OGEN_NATIVE_STATUS_ENABLED_V1"
} else {
    b"OGEN_NATIVE_STATUS_DISABLED_V1"
};
#[derive(Clone, Copy)]
enum Lease {
    Rtc,
    Battery,
}
struct Bus {
    lease: Lease,
    argument: u32,
    preimage: Option<u16>,
    step: u8,
}
impl Bus {
    const fn new(lease: Lease) -> Self {
        Self {
            lease,
            argument: 0,
            preimage: None,
            step: 0,
        }
    }
}
impl pwrap::Registers for Bus {
    fn read(&mut self, offset: u16) -> Result<u32, Error> {
        if offset != pwrap::STATUS {
            return Err(Error::Transport);
        }
        let v = unsafe { crate::arch::aarch64::mmio::read32(0x1000d000 + usize::from(offset)) };
        let address = match self.lease {
            Lease::Rtc => 0xa08,
            Lease::Battery => telemetry::BATTERY_REQUEST,
        };
        if self.argument == (address >> 1) << 16 && v >> 16 & 7 == 6 {
            self.preimage = Some(v as u16);
        }
        Ok(v)
    }
    fn write(&mut self, offset: u16, value: u32) -> Result<(), Error> {
        let allowed = match self.lease {
            Lease::Rtc => &[8u32, 0xa08, 0xa12, 0xa14, 0xa16, 0xa18, 0xa1c, 0xa1e][..],
            Lease::Battery => &[
                8,
                0x3c8,
                telemetry::BATTERY_REQUEST,
                telemetry::BATTERY_RESULT,
            ][..],
        };
        let read = offset == pwrap::COMMAND && allowed.iter().any(|a| value == (*a >> 1) << 16);
        let write = offset == pwrap::COMMAND
            && match (self.lease, self.step, self.preimage) {
                (Lease::Rtc, 0, Some(p)) => {
                    value == (1 << 31) | ((0xa08 >> 1) << 16) | u32::from(p | 0x4320)
                }
                (Lease::Rtc, 1, _) => value == (1 << 31) | ((0xa42 >> 1) << 16) | 1,
                (Lease::Battery, 0, Some(p)) => {
                    value
                        == (1 << 31) | ((telemetry::BATTERY_REQUEST >> 1) << 16) | u32::from(p | 1)
                }
                _ => false,
            };
        if !(read || write || (offset == pwrap::CLEAR_VALID && value == 1)) {
            return Err(Error::Transport);
        }
        if write {
            self.step += 1;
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
struct State {
    utc: Option<(u64, u64)>,
    clock_problem: Option<ClockProblem>,
    clock_diagnostic: Option<u32>,
    next_rtc: u64,
    rtc: telemetry::Rtc,
    rtc_bus: Bus,
    rtc_pending: bool,
    next_battery: u64,
    pending: Option<u64>,
    voltage: Option<(u16, u64)>,
    estimate: gen_system::battery::Estimator,
    level: Option<u8>,
    external: Option<bool>,
    failures: u8,
    resident_sample: Option<u64>,
}
static mut STATE: State = State {
    utc: None,
    clock_problem: None,
    clock_diagnostic: None,
    next_rtc: 0,
    rtc: telemetry::Rtc::new(),
    rtc_bus: Bus::new(Lease::Rtc),
    rtc_pending: false,
    next_battery: 0,
    pending: None,
    voltage: None,
    estimate: gen_system::battery::Estimator::new(),
    level: None,
    external: None,
    failures: 0,
    resident_sample: None,
};
fn enabled() -> bool {
    super::runtime_trial::ENABLED
        || cfg!(all(
            feature = "development-installation",
            not(feature = "device-enrollment")
        ))
}
pub fn poll() {
    if !enabled() {
        return;
    }
    if super::system_charge::ENABLED {
        // Consume the resident sampler's immutable projection. Never issue a
        // second ADC request while that owner holds WACS across deferred polls.
        let ticks = super::super::ticks();
        let sample = super::system_charge::sample(ticks);
        let _guard = crate::scheduler::InterruptGuard::new();
        let slot = &raw mut STATE;
        let s = unsafe { &mut *slot };
        if let Some(sample) = sample {
            if s.resident_sample != Some(sample.observed_at) {
                s.resident_sample = Some(sample.observed_at);
                s.external = Some(sample.input_status & 0x80 != 0);
                s.voltage = Some((
                    sample.voltage_mv,
                    sample.observed_at / (super::super::HZ / 1000),
                ));
                s.level =
                    s.estimate
                        .observe(&super::battery::curve(), sample.voltage_mv, s.external);
            }
        } else {
            s.voltage = None;
            s.external = None;
        }
    }
    let Some(_lease) = super::pmic_owner::take() else {
        return;
    };
    let _guard = crate::scheduler::InterruptGuard::new();
    let slot = &raw mut STATE;
    let s = unsafe { &mut *slot };
    let ticks = super::super::ticks();
    let now = ticks / (super::super::HZ / 1000);
    if !s.rtc_pending && now >= s.next_rtc {
        s.next_rtc = now.saturating_add(60_000);
        s.rtc = telemetry::Rtc::new();
        s.rtc_bus = Bus::new(Lease::Rtc);
        s.rtc_pending = true;
    }
    if s.rtc_pending {
        match s.rtc.poll(&mut s.rtc_bus, &mut Clock, super::super::HZ) {
            Ok(Some(utc)) => {
                s.rtc_pending = false;
                s.utc = Some((utc, super::super::ticks()));
                s.clock_problem = None;
                s.clock_diagnostic = None;
                super::trace::record(0x1c0, utc, 0);
            }
            Ok(None) => {}
            Err(e) => {
                s.rtc_pending = false;
                s.clock_diagnostic = Some(s.rtc.diagnostic());
                super::trace::record(0x1c4, u64::from(s.rtc.diagnostic()), e as u64 + 1);
                s.clock_problem = Some(match e {
                    Error::Invalid => ClockProblem::InvalidCalendar,
                    Error::Timeout | Error::Busy => ClockProblem::Timeout,
                    Error::Identity | Error::Unavailable => ClockProblem::Unsupported,
                    Error::Transport | Error::Failed => ClockProblem::Transport,
                });
                super::trace::record(0x1c0, 0, e as u64 + 1);
            }
        }
    }
    if super::system_charge::ENABLED || s.failures >= 3 {
        return;
    }
    if let Some(at) = s.pending {
        if now.saturating_sub(at) < 5 {
            return;
        }
        match telemetry::battery(&mut Bus::new(Lease::Battery), &mut Clock, super::super::HZ) {
            Ok(Some(mv)) => {
                s.voltage = Some((mv, now));
                s.level = s.estimate.observe(&super::battery::curve(), mv, s.external);
                if let Some(level) = s.level {
                    super::trace::record(0x1c3, u64::from(level), 1);
                }
                s.pending = None;
                s.failures = 0;
                super::trace::record(0x1c1, u64::from(mv), u64::from(s.external.unwrap_or(false)));
            }
            Ok(None) if now.saturating_sub(at) < 100 => {}
            _ => {
                s.pending = None;
                s.voltage = None;
                s.failures += 1;
            }
        }
    } else if now >= s.next_battery {
        s.next_battery = now.saturating_add(10_000);
        let mut bus = Bus::new(Lease::Battery);
        let mut clock = Clock;
        s.external = Reader::default()
            .read(&mut bus, &mut clock, super::super::HZ, Field::Charger)
            .ok()
            .map(|v| v & 0x10 != 0);
        if telemetry::start_battery(&mut bus, &mut clock, super::super::HZ).is_ok() {
            s.pending = Some(now);
        } else {
            s.voltage = None;
            s.failures += 1;
        }
    }
}
pub fn snapshot() -> DeviceStatus {
    core::hint::black_box(MODE);
    if !enabled() {
        return DeviceStatus::default();
    }
    let _guard = crate::scheduler::InterruptGuard::new();
    let slot = &raw const STATE;
    let s = unsafe { &*slot };
    let ticks = super::super::ticks();
    let now = ticks / (super::super::HZ / 1000);
    DeviceStatus {
        utc_seconds: s
            .utc
            .and_then(|(utc, at)| utc.checked_add(ticks.saturating_sub(at) / super::super::HZ)),
        battery_percent: s
            .voltage
            .filter(|(_, at)| now.saturating_sub(*at) <= max_age())
            .and(s.level),
        battery_estimated: true,
        clock_problem: s.clock_problem,
        clock_diagnostic: s.clock_diagnostic,
        cpu_frame: None,
        battery_millivolts: s
            .voltage
            .filter(|(_, at)| now.saturating_sub(*at) <= max_age())
            .map(|(mv, _)| mv),
        external_power: s.external,
    }
}
fn max_age() -> u64 {
    if super::system_charge::ENABLED {
        2_000
    } else {
        30_000
    }
}
