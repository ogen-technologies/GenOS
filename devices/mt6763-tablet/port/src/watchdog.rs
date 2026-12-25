//! Preserve LK's watchdog configuration and feed it only while CPU0 progresses.
//! The reload address/key are confirmed in the exact board LK at 0x5600c758.
//! No mode, timeout, reset, PMIC, clock or security register is written here.
use gen_boot::{Region, fdt::Fdt, reg64};

pub const BASE: u64 = 0x1000_7000;
pub const MODE: u16 = 0;
pub const LENGTH: u16 = 4;
pub const RESTART: u16 = 8;
pub const STATUS: u16 = 12;
pub const RELOAD_KEY: u32 = 0x1971;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Identity,
    Transport,
    Unavailable,
    Clock,
    ConfigurationChanged,
}

pub fn resource(tree: &Fdt<'_>) -> Result<Region, Error> {
    let path = "/toprgu@10007000";
    if tree.required("/", "compatible").ok() != Some(b"mediatek,mt6763\0")
        || tree.required(path, "compatible").ok() != Some(b"mediatek,mt6763-toprgu\0")
    {
        return Err(Error::Identity);
    }
    let area = reg64(tree.required(path, "reg").map_err(|_| Error::Identity)?)
        .map_err(|_| Error::Identity)?;
    if area
        != (Region {
            start: BASE,
            size: 4096,
        })
    {
        return Err(Error::Identity);
    }
    Ok(area)
}

pub trait Registers {
    fn read(&mut self, offset: u16) -> Result<u32, Error>;
    /// Implementations must accept only RESTART/RELOAD_KEY.
    fn write(&mut self, offset: u16, value: u32) -> Result<(), Error>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub mode: u32,
    pub length: u32,
    pub status: u32,
}

impl Snapshot {
    pub fn read(registers: &mut impl Registers) -> Result<Self, Error> {
        let result = Self {
            mode: registers.read(MODE)?,
            length: registers.read(LENGTH)?,
            status: registers.read(STATUS)?,
        };
        if result.mode == u32::MAX
            || result.length == u32::MAX
            || result.status == u32::MAX
            || (result.enabled() && result.length & 0xffe0 == 0)
        {
            return Err(Error::Unavailable);
        }
        Ok(result)
    }

    pub fn enabled(self) -> bool {
        self.mode & 1 != 0
    }

    /// The inherited controller must produce a reset even with CPU IRQs
    /// masked. IRQ-only mode cannot protect a stopped kernel. These mode bits
    /// are checked against the original firmware by recovery_watchdog_check.
    pub fn autonomous_reset(self) -> bool {
        self.enabled() && (self.mode & (1 << 3) == 0 || self.mode & (1 << 6) != 0)
    }

    /// Qualification only: retain the observed timer, never reprogram it.
    /// LENGTH counts 1/64-second units shifted by five; dual mode can take
    /// two periods. Ten seconds per period bounds the reset wait to 20s.
    pub fn recovery_trial_timer(self) -> bool {
        self.autonomous_reset()
            && self.mode & (1 << 8) == 0
            && self.length & 0xffe0 != 0
            && self.length & 0xffe0 <= 10 << 11
    }
}

pub struct Watchdog {
    snapshot: Snapshot,
    last_feed: u64,
    interval: u64,
    feeds: u64,
    failed: bool,
}

impl Watchdog {
    /// No guessed timeout decoding: service the unchanged inherited watchdog
    /// every 10 ms, using the already validated architectural counter.
    pub fn start(registers: &mut impl Registers, now: u64, hz: u64) -> Result<Self, Error> {
        if !(1_000_000..=1_000_000_000).contains(&hz) {
            return Err(Error::Clock);
        }
        let snapshot = Snapshot::read(registers)?;
        let mut result = Self {
            snapshot,
            last_feed: now,
            interval: hz / 100,
            feeds: 0,
            failed: false,
        };
        if snapshot.enabled() {
            registers.write(RESTART, RELOAD_KEY)?;
            result.feeds = 1;
        }
        Ok(result)
    }

    pub fn snapshot(&self) -> Snapshot {
        self.snapshot
    }
    pub fn feed_count(&self) -> u64 {
        self.feeds
    }

    /// A transport failure or changed configuration permanently stops feeding.
    /// No IRQ/timer callback feeds independently of actual forward progress.
    pub fn poll(&mut self, registers: &mut impl Registers, now: u64) -> Result<bool, Error> {
        if self.failed {
            return Err(Error::ConfigurationChanged);
        }
        if !self.snapshot.enabled() || now.wrapping_sub(self.last_feed) < self.interval {
            return Ok(false);
        }
        let result = (|| {
            if registers.read(MODE)? != self.snapshot.mode
                || registers.read(LENGTH)? != self.snapshot.length
            {
                return Err(Error::ConfigurationChanged);
            }
            registers.write(RESTART, RELOAD_KEY)
        })();
        if let Err(error) = result {
            self.failed = true;
            return Err(error);
        }
        self.feeds = self.feeds.saturating_add(1);
        self.last_feed = now;
        Ok(true)
    }
}
