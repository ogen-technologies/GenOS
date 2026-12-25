//! Board-specific MTCMOS protocol, compared to exact original CPU traces.
//! Only power/gate registers are writable. No PLL, voltage or GPU job command.
mod retirement;
pub use retirement::Retirement;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Domain {
    Async,
    Mfg,
    Core0,
    Core1,
}
impl Domain {
    pub const ALL: [Self; 4] = [Self::Async, Self::Mfg, Self::Core0, Self::Core1];
    pub const fn offset(self) -> usize {
        match self {
            Self::Async => 0x334,
            Self::Mfg => 0x338,
            Self::Core0 => 0x33c,
            Self::Core1 => 0x340,
        }
    }
    pub const fn bit(self) -> u32 {
        1 << match self {
            Self::Async => 23,
            Self::Mfg => 4,
            Self::Core0 => 31,
            Self::Core1 => 30,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Register {
    Control(Domain),
    Status,
    StatusSecond,
    MfgAck,
    Way,
    BusStatus,
    BusStatusSecond,
    BusSet,
    BusClear,
    BusSetSecond,
    BusClearSecond,
    AxiStatus,
    Gate,
    GateSet,
    GateClear,
    ClockReset,
    ShutdownControl,
    BusClockControl,
    IdleSelect,
    IdleStatus,
    Id,
    L2Features,
    ShaderFeatures,
    TilerFeatures,
    MemoryFeatures,
    MmuFeatures,
    AsPresent,
    JsPresent,
}
impl Register {
    pub const fn address(self) -> usize {
        match self {
            Self::Control(d) => 0x10006000 + d.offset(),
            Self::Status => 0x10006180,
            Self::StatusSecond => 0x10006184,
            Self::MfgAck => 0x100063d0,
            Self::Way => 0x10001200,
            Self::BusStatus => 0x10001228,
            Self::BusStatusSecond => 0x10001258,
            Self::BusSet => 0x100012a0,
            Self::BusClear => 0x100012a4,
            Self::BusSetSecond => 0x100012a8,
            Self::BusClearSecond => 0x100012ac,
            Self::AxiStatus => 0x1020e000,
            Self::Gate => 0x13000000,
            Self::GateSet => 0x13000004,
            Self::GateClear => 0x13000008,
            Self::ClockReset => 0x13000020,
            Self::ShutdownControl => 0x130000b0,
            Self::BusClockControl => 0x13000010,
            Self::IdleSelect => 0x13000180,
            Self::IdleStatus => 0x13000188,
            Self::Id => 0x13040000,
            Self::L2Features => 0x13040004,
            Self::ShaderFeatures => 0x13040008,
            Self::TilerFeatures => 0x1304000c,
            Self::MemoryFeatures => 0x13040010,
            Self::MmuFeatures => 0x13040014,
            Self::AsPresent => 0x13040018,
            Self::JsPresent => 0x1304001c,
        }
    }
    pub const fn writable(self) -> bool {
        matches!(
            self,
            Self::Control(_)
                | Self::Way
                | Self::BusSet
                | Self::BusClear
                | Self::BusSetSecond
                | Self::BusClearSecond
                | Self::GateSet
                | Self::GateClear
                | Self::ClockReset
                | Self::ShutdownControl
                | Self::BusClockControl
                | Self::IdleSelect
        )
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Clock,
    Transport,
    Timeout,
    Precondition,
    Identity,
}
pub trait Registers {
    fn read(&mut self, register: Register) -> Result<u32, Error>;
    fn write(&mut self, register: Register, value: u32) -> Result<(), Error>;
}
pub trait Counter {
    fn now(&mut self) -> u64;
}
pub struct Sequence {
    hz: u64,
}
impl Sequence {
    pub fn new(hz: u64) -> Result<Self, Error> {
        if hz != 13_000_000 {
            return Err(Error::Clock);
        }
        Ok(Self { hz })
    }
    fn change(
        &self,
        bus: &mut impl Registers,
        r: Register,
        clear: u32,
        set: u32,
    ) -> Result<(), Error> {
        let original = bus.read(r)?;
        if original == u32::MAX {
            return Err(Error::Transport);
        }
        bus.write(r, (original & !clear) | set)
    }
    fn wait(
        &self,
        bus: &mut impl Registers,
        clock: &mut impl Counter,
        r: Register,
        mask: u32,
        expected: u32,
    ) -> Result<(), Error> {
        let start = clock.now();
        for _ in 0..100_000 {
            let value = bus.read(r)?;
            if value == u32::MAX {
                return Err(Error::Transport);
            }
            if value & mask == expected {
                return Ok(());
            }
            if clock.now().wrapping_sub(start) >= self.hz / 50 {
                break;
            }
        }
        Err(Error::Timeout)
    }
    pub fn delay(&self, clock: &mut impl Counter) -> Result<(), Error> {
        let start = clock.now();
        for _ in 0..100_000 {
            if clock.now().wrapping_sub(start) >= self.hz / 10_000 {
                return Ok(());
            }
        }
        Err(Error::Timeout)
    }
    pub fn protect(&self, bus: &mut impl Registers, clock: &mut impl Counter) -> Result<(), Error> {
        self.change(bus, Register::Way, 0x80, 0)?;
        let start = clock.now();
        let mut idle = false;
        for _ in 0..100_000 {
            let value = bus.read(Register::AxiStatus)?;
            if value == u32::MAX {
                return Err(Error::Transport);
            }
            // mfg_way_en accepts either the idle acknowledgement or both
            // outstanding-transaction bits clear. Bit 14 alone is NOT idle.
            if value & (1 << 24) != 0 || value & 0xc000 == 0 {
                idle = true;
                break;
            }
            if clock.now().wrapping_sub(start) >= self.hz / 50 {
                break;
            }
        }
        if !idle {
            return Err(Error::Timeout);
        }
        bus.write(Register::BusSetSecond, 0x380000)?;
        self.wait(bus, clock, Register::BusStatusSecond, 1 << 21, 1 << 21)?;
        bus.write(Register::BusSet, 0x600000)?;
        self.wait(bus, clock, Register::BusStatus, 0x600000, 0x600000)
    }
    /// Exact pm_callback_power_off preface, before clk_disable(bg3d).
    /// An idle indication is mandatory even when the lease submitted no jobs.
    pub fn quiesce(&self, bus: &mut impl Registers, clock: &mut impl Counter) -> Result<(), Error> {
        self.change(bus, Register::ShutdownControl, 1, 0)?;
        self.change(bus, Register::BusClockControl, 0, 1 << 17)?;
        self.change(bus, Register::IdleSelect, 0xff, 3)?;
        self.wait(bus, clock, Register::IdleStatus, 4, 4)
    }
    pub fn domain(
        &self,
        bus: &mut impl Registers,
        clock: &mut impl Counter,
        d: Domain,
        on: bool,
    ) -> Result<(), Error> {
        let control = Register::Control(d);
        if on {
            self.change(bus, control, 0, 4)?;
            self.change(bus, control, 0, 8)?;
            self.wait(bus, clock, Register::Status, d.bit(), d.bit())?;
            self.wait(bus, clock, Register::StatusSecond, d.bit(), d.bit())?;
            self.change(bus, control, 0x10, 0)?;
            self.change(bus, control, 2, 0)?;
            self.change(bus, control, 0, 1)?;
            match d {
                Domain::Async => (),
                Domain::Mfg => {
                    self.wait(bus, clock, Register::MfgAck, 1, 1)?;
                    self.change(bus, control, 0x100, 0)?;
                    self.wait(bus, clock, control, 0x10000, 0)?;
                    self.change(bus, control, 0x200, 0)?;
                    self.wait(bus, clock, control, 0x20000, 0)?;
                }
                Domain::Core0 | Domain::Core1 => {
                    self.change(bus, control, 0x20, 0)?;
                    self.wait(bus, clock, control, 0x40, 0)?;
                }
            }
            if d == Domain::Core1 {
                bus.write(Register::BusClear, 0x600000)?;
                bus.write(Register::BusClearSecond, 0x380000)?;
                self.change(bus, Register::Way, 0, 0x80)?;
            }
        } else {
            if d == Domain::Core1 {
                self.protect(bus, clock)?;
            }
            match d {
                Domain::Async => (),
                Domain::Mfg => {
                    self.change(bus, control, 0, 0x300)?;
                    self.wait(bus, clock, control, 0x30000, 0x30000)?;
                }
                Domain::Core0 | Domain::Core1 => {
                    self.change(bus, control, 0, 0x20)?;
                    self.wait(bus, clock, control, 0x40, 0x40)?;
                }
            }
            self.change(bus, control, 0, 2)?;
            self.change(bus, control, 0, 0x10)?;
            self.change(bus, control, 1, 0)?;
            self.change(bus, control, 4, 0)?;
            self.change(bus, control, 8, 0)?;
            self.wait(bus, clock, Register::Status, d.bit(), 0)?;
            self.wait(bus, clock, Register::StatusSecond, d.bit(), 0)?;
        }
        Ok(())
    }
}

/// One cold GPU domain lease, never permission to submit jobs or map memory.
pub struct Access {
    changed: usize,
    gate: bool,
    identified: Option<u32>,
    control_attempted: bool,
}
pub struct Closed {
    _private: (),
}
impl Default for Access {
    fn default() -> Self {
        Self::new()
    }
}
impl Access {
    pub const fn new() -> Self {
        Self {
            changed: 0,
            gate: false,
            identified: None,
            control_attempted: false,
        }
    }
    /// Consume a complete G71 lease after jobs, caches and AS retirement.
    /// Partial cold activation still uses `close`; the running compositor
    /// must not spin on domain acknowledgements or silently retry a failure.
    pub fn begin_retirement(self, hz: u64, now: u64) -> Result<Retirement, Error> {
        if hz != 13_000_000 {
            return Err(Error::Clock);
        }
        if self.changed != 4 || !self.gate || self.identified != Some(0x60a00002) {
            return Err(Error::Precondition);
        }
        Ok(Retirement::new(now))
    }
    pub fn identify(
        &mut self,
        bus: &mut impl Registers,
        clock: &mut impl Counter,
        hz: u64,
        rail: &crate::pwrap::GpuRail,
    ) -> Result<[u32; 8], Error> {
        let s = Sequence::new(hz)?;
        if self.changed != 0 || !rail.ready() {
            return Err(Error::Precondition);
        }
        let mask = 0xc0800010;
        for r in [Register::Status, Register::StatusSecond] {
            if bus.read(r)? & mask != 0 {
                return Err(Error::Precondition);
            }
        }
        for (i, d) in Domain::ALL.into_iter().enumerate() {
            self.changed = i + 1; // durable in the owner BEFORE the first write
            s.domain(bus, clock, d, true)?;
        }
        s.wait(bus, clock, Register::BusStatus, 0x600000, 0)?;
        s.wait(bus, clock, Register::BusStatusSecond, 0x380000, 0)?;
        s.delay(clock)?;
        bus.write(Register::ClockReset, 0x400)?;
        s.delay(clock)?;
        self.gate = true;
        bus.write(Register::GateClear, 0x400)?;
        s.wait(bus, clock, Register::Gate, 0x400, 0)?;
        s.delay(clock)?;
        let mut result = [0; 8];
        for (slot, r) in result.iter_mut().zip([
            Register::Id,
            Register::L2Features,
            Register::ShaderFeatures,
            Register::TilerFeatures,
            Register::MemoryFeatures,
            Register::MmuFeatures,
            Register::AsPresent,
            Register::JsPresent,
        ]) {
            *slot = bus.read(r)?;
        }
        if matches!(result[0], 0 | u32::MAX) || bus.read(Register::Id)? != result[0] {
            return Err(Error::Identity);
        }
        self.identified = Some(result[0]);
        Ok(result)
    }
    /// One bounded control probe per lease. A failed attempt cannot be replayed
    /// against uncertain state. The caller must close the lease on every result.
    pub fn reset_probe(
        &mut self,
        bus: &mut impl super::control::Registers,
        clock: &mut impl Counter,
        hz: u64,
    ) -> super::control::Report {
        if self.changed != 4
            || !self.gate
            || self.identified != Some(0x60a00002)
            || self.control_attempted
        {
            return super::control::Report::denied();
        }
        self.control_attempted = true;
        super::control::run(bus, clock, hz)
    }
    pub fn close(
        &mut self,
        bus: &mut impl Registers,
        clock: &mut impl Counter,
        hz: u64,
    ) -> Result<Closed, Error> {
        self.identified = None;
        let s = Sequence::new(hz)?;
        if self.gate {
            s.quiesce(bus, clock)?;
            bus.write(Register::GateSet, 0x400)?;
            // The original clock callback issues an ordered command; it does
            // not wait for this gate status to latch after stopping its clock.
            // A gate command is NOT our power-off proof: bus protection, SRAM
            // acknowledgements and BOTH independent SPM status banks below are.
            self.gate = false;
        }
        // If activation stopped before core1, still close the GPU bus before
        // touching its parents. No caller may cut the rail on an uncertain close.
        if self.changed != 0 && self.changed < 4 {
            s.protect(bus, clock)?;
        }
        while self.changed > 0 {
            s.domain(bus, clock, Domain::ALL[self.changed - 1], false)?;
            self.changed -= 1;
        }
        for r in [Register::Status, Register::StatusSecond] {
            s.wait(bus, clock, r, 0xc0800010, 0)?;
        }
        Ok(Closed { _private: () })
    }
}
