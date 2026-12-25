//! Dedicated command scope for one staged scene address space. The public
//! diagnostic adapters keep their fixed tables, job heads and cache ranges.
use super::{device::COUNTER_HZ, layout::StagedTables, packets::Pass};
use crate::gpu::{
    cache::{Access, Sync},
    dma,
    memory::{Error, Register, Registers, Run},
    power::Counter,
};

const RETIRE_TICKS: u64 = COUNTER_HZ / 2;

#[derive(Clone, Copy)]
enum State {
    Cold,
    Active,
    Retiring(u64),
    Retired,
    Faulted,
}

#[derive(Clone, Copy)]
enum Stop {
    Clean,
    Shaders,
    Tiler,
    Root,
    FinalClean,
    L2,
    Verify,
}

pub struct Space<B> {
    bus: B,
    tables: StagedTables,
    pass: Option<Pass>,
    state: State,
    stop: Stop,
    sync: Option<Sync>,
    last_tick: u64,
    observation: (u16, u32),
}

impl<B: Registers> Space<B> {
    pub fn new(bus: B, tables: StagedTables) -> Self {
        Self {
            bus,
            tables,
            pass: None,
            state: State::Cold,
            stop: Stop::Clean,
            sync: None,
            last_tick: 0,
            observation: (0, 0),
        }
    }

    /// Boot-only operation on the qualified G71 at the qualified clock.
    /// Tables and code are already published, power and reset already owned.
    pub fn open(&mut self, clock: &mut impl Counter, hz: u64) -> Result<(), Error> {
        if hz != COUNTER_HZ || !matches!(self.state, State::Cold) {
            return Err(Error::Precondition);
        }
        self.state = State::Faulted;
        let root = self.tables.root;
        let mut run = Run::for_scene(&mut self.bus, clock, root);
        run.expect(0xc4, 0x4fe)?;
        dma::activate_at(&mut run, &mut dma::Report::denied(), root)?;
        run.power_tiler()?;
        self.state = State::Active;
        Ok(())
    }

    /// Closed Pass values come from the scene encoder. Check that both heads
    /// lie in the admitted command aperture before authorizing their writes.
    pub fn select(&mut self, pass: Pass) {
        let map = self.tables.commands;
        let valid = |head: u32| {
            let head = u64::from(head);
            head >= map.virtual_start
                && head + 64 <= map.virtual_start + map.physical.size
                && head.is_multiple_of(64)
        };
        self.pass =
            (valid(pass.fragment_head()) && pass.geometry_head().is_none_or(valid)).then_some(pass);
    }

    fn read_named(&mut self, offset: u16) -> Result<u32, Error> {
        let value = self.bus.read(Register::named(offset))?;
        self.observation = (offset, value);
        if value == u32::MAX {
            return Err(Error::Transport);
        }
        Ok(value)
    }

    /// No job is allowed to start once retirement begins. The renderer must
    /// have drained and invalidated all caches and retired both hardware readers.
    /// Shaders, tiler, AS and L2 retire before the electrical owner can close.
    pub fn retire(&mut self, now: u64) -> Result<bool, Error> {
        let result = self.retire_step(now);
        if result.is_err() {
            self.state = State::Faulted;
        }
        result
    }
    fn retire_step(&mut self, now: u64) -> Result<bool, Error> {
        match self.state {
            State::Active => {
                self.check_faults()?;
                for offset in [0x1000, 0x1008, 0x1010, 0x1860, 0x18e0, 0x1960] {
                    if self.read_named(offset)? != 0 {
                        return Err(Error::Readback);
                    }
                }
                if self.read_named(0x2428)? & 1 != 0 || self.read_named(0x2400)? != self.tables.root
                {
                    return Err(Error::Precondition);
                }
                self.state = State::Retiring(now);
                self.pass = None;
                self.last_tick = now;
                self.sync = Some(Sync::clean(now));
                Ok(false)
            }
            State::Retiring(start) => {
                if now < self.last_tick {
                    return Err(Error::Clock);
                }
                self.last_tick = now;
                if now.checked_sub(start).ok_or(Error::Clock)? >= RETIRE_TICKS {
                    return Err(Error::Timeout);
                }
                self.stop_step(now)
            }
            State::Retired => Ok(true),
            _ => Err(Error::Precondition),
        }
    }

    fn stop_step(&mut self, now: u64) -> Result<bool, Error> {
        match self.stop {
            Stop::Clean | Stop::FinalClean => {
                let mut sync = self.sync.take().ok_or(Error::Precondition)?;
                if !sync.poll(&mut Maintenance { space: self }, now)? {
                    self.sync = Some(sync);
                    return Ok(false);
                }
                if matches!(self.stop, Stop::Clean) {
                    self.bus.write(Register::named(0x1c0), 3)?;
                    self.stop = Stop::Shaders;
                } else {
                    self.bus.write(Register::named(0x1e0), 1)?;
                    self.stop = Stop::L2;
                }
            }
            Stop::Shaders => {
                if self.read_named(0x200)? != 0 || self.read_named(0x140)? != 0 {
                    return Ok(false);
                }
                if self.read_named(0x144)? != 0 {
                    return Err(Error::Readback);
                }
                self.bus.write(Register::named(0x1d0), 1)?;
                self.stop = Stop::Tiler;
            }
            Stop::Tiler => {
                if self.read_named(0x210)? != 0 || self.read_named(0x150)? != 0 {
                    return Ok(false);
                }
                if self.read_named(0x154)? != 0 {
                    return Err(Error::Readback);
                }
                for (offset, value) in [(0x2400, 0), (0x2404, 0), (0x2418, 1)] {
                    self.bus.write(Register::named(offset), value)?;
                }
                self.stop = Stop::Root;
            }
            Stop::Root => {
                if self.read_named(0x2428)? & 1 != 0 {
                    return Ok(false);
                }
                if self.read_named(0x2400)? != 0 || self.read_named(0x2404)? != 0 {
                    return Err(Error::Readback);
                }
                self.sync = Some(Sync::clean(now));
                self.stop = Stop::FinalClean;
            }
            Stop::L2 => {
                if self.read_named(0x220)? != 0 || self.read_named(0x160)? != 0 {
                    return Ok(false);
                }
                self.bus.write(Register::named(0x24), 0x600)?;
                self.stop = Stop::Verify;
            }
            Stop::Verify => {
                for offset in [
                    0x140, 0x144, 0x150, 0x154, 0x160, 0x164, 0x200, 0x204, 0x210, 0x214, 0x220,
                    0x224, 0x1000, 0x1008, 0x1010, 0x1860, 0x18e0, 0x1960, 0x2000, 0x2400, 0x2404,
                    0x2428,
                ] {
                    if self.read_named(offset)? != 0 {
                        return Err(Error::Readback);
                    }
                }
                if self.read_named(0x20)? & 0x81 != 0 {
                    return Err(Error::Fault);
                }
                self.state = State::Retired;
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub fn retired(&self) -> bool {
        matches!(self.state, State::Retired)
    }
    pub fn observation(&self) -> (u16, u32) {
        self.observation
    }
}

struct Maintenance<'a, B> {
    space: &'a mut Space<B>,
}
impl<B: Registers> Registers for Maintenance<'_, B> {
    fn read(&mut self, register: Register) -> Result<u32, Error> {
        self.space.read_named(register.offset())
    }
    fn write(&mut self, register: Register, value: u32) -> Result<(), Error> {
        if !matches!((register.offset(), value), (0x24, 0x20000) | (0x30, 8)) {
            return Err(Error::Precondition);
        }
        self.space.bus.write(register, value)
    }
}
impl<B: Registers> Access for Maintenance<'_, B> {
    fn check_faults(&mut self) -> Result<(), Error> {
        if self.space.read_named(0x20)? & 0x81 != 0 || self.space.read_named(0x2000)? != 0 {
            return Err(Error::Fault);
        }
        Ok(())
    }
}

impl<B: Registers> Registers for Space<B> {
    fn read(&mut self, register: Register) -> Result<u32, Error> {
        if !matches!(self.state, State::Active) {
            return Err(Error::Precondition);
        }
        self.read_named(register.offset())
    }
    fn write(&mut self, register: Register, value: u32) -> Result<(), Error> {
        // The warm path cannot reprogram the root, power or any other AS.
        if !matches!(self.state, State::Active)
            || !matches!(register.offset(), 0x24 | 0x30 | 0x1004 | 0x1840..=0x1870
                | 0x18c0..=0x18f0 | 0x2410..=0x2418)
            || !register.permits_scene_write(value, self.tables.root, self.pass)
            || (register.offset() == 0x2418 && value == 1)
        {
            return Err(Error::Precondition);
        }
        self.bus.write(register, value)
    }
}
impl<B: Registers> Access for Space<B> {
    fn check_faults(&mut self) -> Result<(), Error> {
        if self.read(Register::named(0x20))? & 0x81 != 0 || self.read(Register::named(0x2000))? != 0
        {
            return Err(Error::Fault);
        }
        Ok(())
    }
}
