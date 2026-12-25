//! Optional observations: absence must never be displayed as a fabricated value.
#[derive(Clone, Copy, Default, Debug, Eq, PartialEq)]
pub struct DeviceStatus {
    pub battery_percent: Option<u8>,
    /// Voltage/profile estimate rather than a calibrated coulomb-counting gauge.
    pub battery_estimated: bool,
    pub battery_millivolts: Option<u16>,
    /// Cable/power present, not a claim that the battery is accepting charge.
    pub external_power: Option<bool>,
    pub cpu_frame: Option<CpuFrameStats>,
    pub utc_seconds: Option<u64>,
    pub clock_problem: Option<ClockProblem>,
    /// Optional platform diagnostic, opaque to the common UI. No register
    /// address or access authority is granted by this read-only support code.
    pub clock_diagnostic: Option<u32>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClockProblem {
    Timeout,
    InvalidCalendar,
    Transport,
    Unsupported,
}
/// CPU rendering stages, measured at the supervisor boundary, not inferred
/// scanout/vsync latency. BSPs can retain bounded diagnostics without UI data.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct FrameTiming {
    pub render_us: u64,
    pub scale_us: u64,
    pub present_us: u64,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CpuFrameStats {
    pub samples: u64,
    pub timing: FrameTiming,
}
pub fn unix_seconds(date: Date, second: u8) -> Option<u64> {
    let leap = |y: u16| y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
    if !(1970..=2100).contains(&date.year)
        || !(1..=12).contains(&date.month)
        || date.hour > 23
        || date.minute > 59
        || second > 59
    {
        return None;
    }
    let months = [
        31,
        if leap(date.year) { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if date.day == 0 || u64::from(date.day) > months[usize::from(date.month - 1)] {
        return None;
    }
    let years: u64 = (1970..date.year)
        .map(|y| if leap(y) { 366 } else { 365 })
        .sum();
    let days =
        years + months[..usize::from(date.month - 1)].iter().sum::<u64>() + u64::from(date.day - 1);
    Some(
        days * 86400
            + u64::from(date.hour) * 3600
            + u64::from(date.minute) * 60
            + u64::from(second),
    )
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Date {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
}
pub fn utc_date(seconds: u64) -> Option<Date> {
    if seconds > u32::MAX as u64 {
        return None;
    }
    let mut days = seconds / 86400;
    let mut year = 1970u16;
    let leap = |y: u16| y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
    loop {
        let length = if leap(year) { 366 } else { 365 };
        if days < length {
            break;
        }
        days -= length;
        year += 1;
    }
    let lengths = [
        31,
        if leap(year) { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    let mut month = 0;
    while days >= lengths[month] {
        days -= lengths[month];
        month += 1;
    }
    Some(Date {
        year,
        month: month as u8 + 1,
        day: days as u8 + 1,
        hour: (seconds / 3600 % 24) as u8,
        minute: (seconds / 60 % 60) as u8,
    })
}

/// Provenance accepted only from the trusted clock owner. A wall-clock UI
/// value, unauthenticated NITZ, or readable RTC is not a qualification.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UtcProvenance {
    /// Authenticated synchronization with a bounded error estimate.
    AuthenticatedSynchronization,
    /// BSP-attested RTC continuity/calibration, including power-loss checks.
    AttestedRtc,
}
/// Cached qualified observation. Construction does not perform I/O or turn a
/// calendar value into proof: the trusted BSP must establish the provenance.
/// Its uncertainty must cover drift until expiry. The generation increases
/// on replacement/renewal within each provenance during this boot; a withdrawn
/// generation can never become qualified again by replaying its old reading.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct QualifiedUtc {
    seconds: u64,
    observed_us: u64,
    valid_until_us: u64,
    uncertainty_us: u32,
    generation: u64,
    provenance: UtcProvenance,
}
impl QualifiedUtc {
    pub const MAX_AGE_US: u64 = 60_000_000;
    pub const MAX_UNCERTAINTY_US: u32 = 30_000_000;
    pub fn new(
        seconds: u64,
        observed_us: u64,
        valid_until_us: u64,
        uncertainty_us: u32,
        generation: u64,
        provenance: UtcProvenance,
    ) -> Option<Self> {
        if !(946_684_800..4_102_444_800).contains(&seconds)
            || valid_until_us <= observed_us
            || valid_until_us - observed_us > Self::MAX_AGE_US
            || uncertainty_us > Self::MAX_UNCERTAINTY_US
            || generation == 0
        {
            return None;
        }
        Some(Self {
            seconds,
            observed_us,
            valid_until_us,
            uncertainty_us,
            generation,
            provenance,
        })
    }
    pub const fn provenance(self) -> UtcProvenance {
        self.provenance
    }
    pub const fn generation(self) -> u64 {
        self.generation
    }
    pub const fn uncertainty_us(self) -> u32 {
        self.uncertainty_us
    }
    pub fn at(self, now_us: u64) -> Option<u64> {
        if now_us < self.observed_us || now_us >= self.valid_until_us {
            return None;
        }
        let utc = self
            .seconds
            .checked_add((now_us - self.observed_us) / 1_000_000)?;
        (utc < 4_102_444_800).then_some(utc)
    }
}
/// Consumer-side rollback rejection across refreshes and revoked observations.
/// The watermark is public clock metadata; it may survive a private lock.
#[derive(Default)]
pub struct UtcTracker {
    last_now: Option<u64>,
    last_utc: Option<u64>,
    last_generation: [u64; 2],
    retired: [u64; 2],
}
impl UtcTracker {
    pub const fn new() -> Self {
        Self {
            last_now: None,
            last_utc: None,
            last_generation: [0; 2],
            retired: [0; 2],
        }
    }
    pub fn observe(&mut self, reading: Option<QualifiedUtc>, now_us: u64) -> Option<u64> {
        if self.last_now.is_some_and(|old| now_us < old) {
            self.retired = self.last_generation;
            return None;
        }
        self.last_now = Some(now_us);
        let Some(reading) = reading else {
            self.retired = self.last_generation;
            return None;
        };
        let slot = match reading.provenance {
            UtcProvenance::AuthenticatedSynchronization => 0,
            UtcProvenance::AttestedRtc => 1,
        };
        if reading.generation < self.last_generation[slot]
            || reading.generation <= self.retired[slot]
        {
            return None;
        }
        self.last_generation[slot] = reading.generation;
        let Some(utc) = reading.at(now_us) else {
            self.retired[slot] = reading.generation;
            return None;
        };
        if self.last_utc.is_some_and(|old| utc < old) {
            self.retired[slot] = reading.generation;
            return None;
        }
        self.last_utc = Some(utc);
        Some(utc)
    }
}
