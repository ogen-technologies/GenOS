//! Exclusive GICv3 SPI lease shared by board peripheral owners.
//! Never changes security groups or global control.
//! No address, board IRQ number, allocator or interrupt-context polling here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Security {
    TwoWorlds,
    SingleWorld,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Error {
    Identity = 1,
    Security,
    Owned,
    Busy,
    Transport,
    Readback,
}
pub trait Registers {
    fn read32(&mut self, offset: u32) -> Result<u32, Error>;
    fn write32(&mut self, offset: u32, value: u32) -> Result<(), Error>;
    fn priority(&mut self, intid: u32) -> Result<u8, Error>;
    fn set_priority(&mut self, intid: u32, value: u8) -> Result<(), Error>;
    fn route(&mut self, intid: u32) -> Result<u64, Error>;
    fn set_route(&mut self, intid: u32, value: u64) -> Result<(), Error>;
}
/// Exclusive peripheral owner, called only after the SPI is confirmed disabled
/// and inactive. Mask and deassert the source, including its board polarity,
/// before allowing a stale level-pending bit to be discarded. Retain rollback
/// intent on failure; restore that peripheral state only after `Lease::stop`.
pub trait LevelSource {
    fn quiesce(&mut self) -> Result<(), Error>;
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub control: u32,
    pub typer: u32,
    pub group: u32,
    pub enabled: u32,
    pub pending: u32,
    pub active: u32,
    pub configuration: u32,
    pub priority: u8,
    pub route: u64,
}
pub struct Lease {
    intid: u32,
    security: Security,
    saved: Option<Snapshot>,
    changed: bool,
}
impl Lease {
    pub fn new(intid: u32, security: Security) -> Result<Self, Error> {
        if !(32..1020).contains(&intid) {
            return Err(Error::Identity);
        }
        Ok(Self {
            intid,
            security,
            saved: None,
            changed: false,
        })
    }
    fn offset(&self, base: u32) -> u32 {
        base + self.intid / 32 * 4
    }
    fn bit(&self) -> u32 {
        1 << (self.intid % 32)
    }
    fn config(&self) -> u32 {
        0xc00 + self.intid / 16 * 4
    }
    fn config_mask(&self) -> u32 {
        3 << ((self.intid % 16) * 2)
    }
    fn wait(&self, bus: &mut impl Registers) -> Result<(), Error> {
        for _ in 0..100_000 {
            let c = bus.read32(0)?;
            if c == u32::MAX {
                return Err(Error::Transport);
            }
            if c & (1 << 31) == 0 {
                return Ok(());
            }
            core::hint::spin_loop();
        }
        Err(Error::Busy)
    }
    pub fn snapshot(&self, bus: &mut impl Registers) -> Result<Snapshot, Error> {
        if bus.read32(0xffe8)? & 0xf0 != 0x30 {
            return Err(Error::Identity);
        }
        Ok(Snapshot {
            control: bus.read32(0)?,
            typer: bus.read32(4)?,
            group: bus.read32(self.offset(0x80))?,
            enabled: bus.read32(self.offset(0x100))?,
            pending: bus.read32(self.offset(0x200))?,
            active: bus.read32(self.offset(0x300))?,
            configuration: bus.read32(self.config())?,
            priority: bus.priority(self.intid)?,
            route: bus.route(self.intid)?,
        })
    }
    /// CPU IRQs masked by caller; the peripheral source must also be masked.
    pub fn prepare(&mut self, bus: &mut impl Registers) -> Result<(), Error> {
        self.claim(bus, false)?;
        self.configure(bus)
    }
    /// Admission for a proven, exclusively owned level source. Unlike the
    /// strict path, an inherited pending bit may be cleared after quiescence.
    /// A still-asserted line can never become enabled by this operation.
    pub fn prepare_level(
        &mut self,
        bus: &mut impl Registers,
        source: &mut impl LevelSource,
    ) -> Result<(), Error> {
        self.claim(bus, true)?;
        source.quiesce()?;
        self.configure(bus)
    }
    fn claim(&mut self, bus: &mut impl Registers, quiescent_level: bool) -> Result<(), Error> {
        if self.saved.is_some() {
            return Err(Error::Owned);
        }
        let s = self.snapshot(bus)?;
        let expected = 0x12
            | if self.security == Security::SingleWorld {
                0x40
            } else {
                0
            };
        // With DS=0, IGROUPR is RAZ/WI at non-secure EL1. Zero says nothing
        // about ownership. The priority/route/enable readbacks below reject
        // inaccessible secure SPIs without changing their group assignment.
        if s.control & 0x80000052 != expected
            || self.security == Security::SingleWorld && s.group & self.bit() == 0
        {
            return Err(Error::Security);
        }
        if (s.typer & 31) < self.intid / 32 {
            return Err(Error::Identity);
        }
        if (s.enabled | s.active) & self.bit() != 0
            || !quiescent_level && s.pending & self.bit() != 0
        {
            return Err(Error::Owned);
        }
        self.saved = Some(s);
        // Retain recovery intent before the first write, including failed writes.
        self.changed = true;
        bus.write32(self.offset(0x180), self.bit())?;
        self.wait(bus)?;
        if (bus.read32(self.offset(0x100))? | bus.read32(self.offset(0x300))?) & self.bit() != 0 {
            return Err(Error::Busy);
        }
        Ok(())
    }
    fn configure(&mut self, bus: &mut impl Registers) -> Result<(), Error> {
        let s = self.saved.ok_or(Error::Owned)?;
        bus.set_priority(self.intid, 0x60)?;
        bus.write32(self.config(), s.configuration & !self.config_mask())?;
        bus.set_route(self.intid, 0)?; // sole qualified boot CPU has affinity zero
        if bus.priority(self.intid)? != 0x60
            || bus.route(self.intid)? != 0
            || bus.read32(self.config())? & self.config_mask() != 0
        {
            return Err(Error::Readback);
        }
        bus.write32(self.offset(0x280), self.bit())?;
        if bus.read32(self.offset(0x200))? & self.bit() != 0 {
            return Err(Error::Busy);
        }
        bus.write32(self.offset(0x100), self.bit())?;
        self.wait(bus)?;
        if bus.read32(self.offset(0x100))? & self.bit() == 0 {
            return Err(Error::Readback);
        }
        Ok(())
    }
    /// Peripheral must be masked and deasserted before stop. Never clears an
    /// active interrupt to conceal a missing EOI; never restores a pending IRQ.
    pub fn stop(&mut self, bus: &mut impl Registers) -> Result<(), Error> {
        if !self.changed {
            return Ok(());
        }
        self.begin_stop(bus)?;
        self.wait(bus)?;
        self.finish_stop(bus)
    }
    /// Same teardown split for a live driver that cannot wait under DAIF.
    pub fn begin_stop(&self, bus: &mut impl Registers) -> Result<(), Error> {
        if self.changed {
            bus.write32(self.offset(0x180), self.bit())?;
        }
        Ok(())
    }
    /// Only after begin_stop. A pending write does not release ownership.
    pub fn poll_stop(&mut self, bus: &mut impl Registers) -> Result<bool, Error> {
        if !self.changed {
            return Ok(true);
        }
        let control = bus.read32(0)?;
        if control == u32::MAX {
            return Err(Error::Transport);
        }
        if control & (1 << 31) != 0 {
            return Ok(false);
        }
        self.finish_stop(bus)?;
        Ok(true)
    }
    fn finish_stop(&mut self, bus: &mut impl Registers) -> Result<(), Error> {
        if !self.changed {
            return Ok(());
        }
        let s = self.saved.ok_or(Error::Owned)?;
        if (bus.read32(self.offset(0x100))? | bus.read32(self.offset(0x300))?) & self.bit() != 0 {
            return Err(Error::Busy);
        }
        bus.write32(self.offset(0x280), self.bit())?;
        if bus.read32(self.offset(0x200))? & self.bit() != 0 {
            return Err(Error::Busy);
        }
        bus.set_route(self.intid, s.route)?;
        let current = bus.read32(self.config())?;
        bus.write32(
            self.config(),
            (current & !self.config_mask()) | (s.configuration & self.config_mask()),
        )?;
        bus.set_priority(self.intid, s.priority)?;
        if bus.route(self.intid)? != s.route
            || bus.priority(self.intid)? != s.priority
            || bus.read32(self.config())? & self.config_mask()
                != s.configuration & self.config_mask()
        {
            return Err(Error::Readback);
        }
        self.changed = false;
        Ok(())
    }
}
