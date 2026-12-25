//! Absolute deadlines and bounded, hysteretic quality changes.
/// Round towards the future: flooring a half tick at 62.5 MHz can wake just
/// before `ready()`, accidentally deferring a frame by a whole timer period.
pub fn deadline_ticks(microseconds: u64, frequency: u64) -> u64 {
    (microseconds / 1_000_000)
        .saturating_mul(frequency)
        .saturating_add(
            (microseconds % 1_000_000)
                .saturating_mul(frequency)
                .div_ceil(1_000_000),
        )
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Quality {
    High,
    Medium,
    Low,
}
impl Quality {
    pub const fn divisor(self) -> u8 {
        match self {
            Self::High => 4,
            Self::Medium => 8,
            Self::Low => 16,
        }
    }
}
pub struct FramePacer {
    hz: u32,
    next_us: u64,
    last_us: Option<u64>,
    pub missed: u64,
}
impl FramePacer {
    pub const fn new(hz: u32) -> Self {
        Self {
            hz: if hz == 30 || hz == 60 || hz == 90 || hz == 120 {
                hz
            } else {
                60
            },
            next_us: 0,
            last_us: None,
            missed: 0,
        }
    }
    pub const fn hz(&self) -> u32 {
        self.hz
    }
    pub const fn period_us(&self) -> u64 {
        if self.hz == 30 {
            33_334
        } else {
            1_000_000 / self.hz as u64
        }
    }
    pub const fn deadline_us(&self) -> u64 {
        self.next_us
    }
    pub fn set_hz(&mut self, hz: u32, now: u64) {
        if matches!(hz, 30 | 60 | 90 | 120) && self.hz != hz {
            self.hz = hz;
            self.next_us = if hz == 30 {
                self.last_us
                    .map_or(now, |last| now.max(last.saturating_add(self.period_us())))
            } else {
                now
            };
        }
    }
    pub fn ready(&self, now: u64) -> bool {
        now >= self.next_us
    }
    pub fn submitted(&mut self, now: u64) {
        self.last_us = Some(now);
        let period = self.period_us();
        if self.next_us == 0 {
            self.next_us = now.saturating_add(period);
            return;
        }
        let late = now.saturating_sub(self.next_us) / period;
        self.missed = self.missed.saturating_add(late);
        if self.hz == 30 {
            // Energy policy is a ceiling. Late work cannot cause a short
            // catch-up interval and a second ordinary submission immediately.
            self.next_us = now.saturating_add(period);
            return;
        }
        self.next_us = self
            .next_us
            .saturating_add((late + 1).saturating_mul(period));
    }
    pub fn idle(&mut self) {
        // An energy ceiling survives a quiet iteration between discrete input
        // events. Retaining a timestamp does not schedule an idle timer wake.
        if self.hz != 30 {
            self.next_us = 0;
        }
    }
}

/// CPU presentation only increases cadence after three cheap visible frames.
/// A slow frame immediately releases the extra CPU budget. Idle scheduling
/// and the explicit energy cap remain owned by the display controller.
#[derive(Default)]
pub struct CpuMotionRate {
    cheap_frames: u8,
}
impl CpuMotionRate {
    pub fn record(&mut self, work_us: u64) {
        if work_us <= 4_000 {
            self.cheap_frames = self.cheap_frames.saturating_add(1).min(3);
        } else if work_us >= 7_000 || self.cheap_frames < 3 {
            self.cheap_frames = 0;
        }
    }
    /// Anchor to the beginning of the work. Over-budget frames yield at least
    /// one eighth of their cost; no burst of immediate catch-up submissions.
    pub fn next_frame_us(&self, start: u64, finish: u64, ceiling: u32) -> u64 {
        let period = 1_000_000u64.div_ceil(u64::from(self.hz(ceiling).max(1)));
        start
            .saturating_add(period)
            .max(finish.saturating_add(finish.saturating_sub(start) / 8))
    }
    pub fn hz(&self, ceiling: u32) -> u32 {
        if self.cheap_frames == 3 {
            ceiling.min(120)
        } else {
            ceiling.min(60)
        }
    }
}

pub struct AdaptiveQuality {
    pub quality: Quality,
    pub hz: u32,
    since: u64,
    samples: u32,
    late: u32,
    bad: u8,
    good: u8,
    ceiling: Quality,
    max_hz: u32,
}
impl Default for AdaptiveQuality {
    fn default() -> Self {
        Self::new()
    }
}
impl AdaptiveQuality {
    pub const fn new() -> Self {
        Self {
            quality: Quality::High,
            hz: 120,
            since: 0,
            samples: 0,
            late: 0,
            bad: 0,
            good: 0,
            ceiling: Quality::High,
            max_hz: 120,
        }
    }
    /// A user-selected ceiling survives automatic recovery from overload.
    pub fn limited(ceiling: Quality, max_hz: u32) -> Self {
        let max_hz = if matches!(max_hz, 30 | 60 | 90 | 120) {
            max_hz
        } else {
            60
        };
        Self {
            quality: ceiling,
            hz: max_hz,
            ceiling,
            max_hz,
            ..Self::new()
        }
    }
    /// End an active observation window without changing the chosen quality.
    /// Sporadic gestures separated by idle time are not sustained overload.
    pub fn pause(&mut self) {
        self.since = 0;
        self.samples = 0;
        self.late = 0;
        self.bad = 0;
        self.good = 0;
    }
    /// Called only for active submitted frames; pause between motion windows.
    pub fn sample(&mut self, now_us: u64, work_us: u64) -> bool {
        if self.since == 0 {
            self.since = now_us;
        }
        self.samples = self.samples.saturating_add(1);
        self.late += u32::from(work_us > 1_000_000 / u64::from(self.hz));
        if now_us.saturating_sub(self.since) < 1_000_000 {
            return false;
        }
        let bad = self.late.saturating_mul(100) > self.samples;
        let comfortable = self.late == 0 && self.samples >= self.hz / 2;
        self.bad = if bad { self.bad.saturating_add(1) } else { 0 };
        self.good = if comfortable {
            self.good.saturating_add(1)
        } else {
            0
        };
        self.samples = 0;
        self.late = 0;
        self.since = now_us;
        let previous = (self.quality, self.hz);
        if self.bad >= 3 {
            match self.quality {
                Quality::High => self.quality = Quality::Medium,
                Quality::Medium => self.quality = Quality::Low,
                Quality::Low => self.hz = if self.hz == 120 { 90 } else { 60 },
            }
            self.bad = 0;
            self.good = 0;
        } else if self.good >= 5 {
            if self.hz < self.max_hz {
                self.hz = (if self.hz == 60 { 90 } else { 120 }).min(self.max_hz);
            } else {
                self.quality = match self.quality {
                    Quality::Low => Quality::Medium,
                    _ => Quality::High,
                };
            }
            self.good = 0;
        }
        self.quality = self.quality.max(self.ceiling);
        self.hz = self.hz.min(self.max_hz);
        previous != (self.quality, self.hz)
    }
}
