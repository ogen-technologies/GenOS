//! A single VSRAM_GPU enable-bit lease at the observed 900/800 mV point.
//! No voltage/mode/VPROC/VCORE writer exists. Failure never implies cleanup.
use super::{Counter, Error, Field, Reader, Registers};

pub struct GpuRail {
    original: Option<u16>,
    ready: bool,
    restoration: Option<Restoration>,
}
struct Restoration {
    phase: u8,
    began: u64,
    transfer: Option<super::transaction::Transaction>,
    failed: Option<Error>,
}
impl Default for GpuRail {
    fn default() -> Self {
        Self::new()
    }
}
impl GpuRail {
    pub const fn new() -> Self {
        Self {
            original: None,
            ready: false,
            restoration: None,
        }
    }
    pub fn ready(&self) -> bool {
        self.ready
    }
    pub fn changed(&self) -> bool {
        self.original.is_some()
    }

    fn write(
        r: &mut impl Registers,
        c: &mut impl Counter,
        hz: u64,
        value: u16,
    ) -> Result<(), Error> {
        Reader::wait(r, c, hz, false)?;
        r.write(
            super::COMMAND,
            (1 << 31) | ((0x1146 >> 1) << 16) | u32::from(value),
        )?;
        Reader::wait(r, c, hz, false)?;
        Ok(())
    }
    pub fn enable(
        &mut self,
        r: &mut impl Registers,
        c: &mut impl Counter,
        hz: u64,
    ) -> Result<(), Error> {
        if hz != 13_000_000 || self.original.is_some() || self.restoration.is_some() {
            return Err(Error::Invalid);
        }
        let mut reader = Reader::default();
        for (field, mask, expected) in [
            (Field::ChipId, 0xffff, 0x5640),
            (Field::GpuSramEnable, 0xffff, 0),
            (Field::GpuSramActual, 3, 0),
            (Field::GpuSramRequestedVoltage, 127, 64),
            (Field::GpuSramVoltage, 0x7f00, 0x4000),
            (Field::VprocEnable, 3, 1),
            (Field::VprocActual, 3, 3),
            (Field::VprocVoltage, 127, 48),
            (Field::VprocRequestedVoltage, 127, 48),
        ] {
            if reader.read(r, c, hz, field)? & mask != expected {
                return Err(Error::Identity);
            }
        }
        self.original = Some(0); // intention first, including uncertain transport
        Self::write(r, c, hz, 1)?;
        if reader.read(r, c, hz, Field::GpuSramEnable)? != 1 {
            return Err(Error::Transport);
        }
        let start = c.now();
        for _ in 0..1000 {
            if reader.read(r, c, hz, Field::GpuSramActual)? & 3 == 3 {
                if reader.read(r, c, hz, Field::GpuSramVoltage)? & 0x7f00 != 0x4000
                    || reader.read(r, c, hz, Field::VprocVoltage)? & 127 != 48
                {
                    return Err(Error::Identity);
                }
                self.ready = true;
                return Ok(());
            }
            if c.now().wrapping_sub(start) >= hz / 50 {
                break;
            }
        }
        Err(Error::Timeout)
    }
    pub fn restore(
        &mut self,
        r: &mut impl Registers,
        c: &mut impl Counter,
        hz: u64,
        _closed: &crate::gpu::power::Closed,
    ) -> Result<(), Error> {
        if hz != 13_000_000 || self.restoration.is_some() {
            return Err(Error::Invalid);
        }
        self.ready = false;
        let Some(original) = self.original else {
            return Ok(());
        };
        let mut reader = Reader::default();
        if reader.read(r, c, hz, Field::ChipId)? != 0x5640 {
            return Err(Error::Identity);
        }
        let current = reader.read(r, c, hz, Field::GpuSramEnable)?;
        if current & !1 != original & !1 {
            return Err(Error::Identity);
        }
        Self::write(r, c, hz, original)?;
        if reader.read(r, c, hz, Field::GpuSramEnable)? != original {
            return Err(Error::Transport);
        }
        let start = c.now();
        let mut disabled = false;
        for _ in 0..1000 {
            if reader.read(r, c, hz, Field::GpuSramActual)? & 1 == 0 {
                disabled = true;
                break;
            }
            if c.now().wrapping_sub(start) >= hz / 50 {
                break;
            }
        }
        if !disabled {
            return Err(Error::Timeout);
        }
        self.original = None;
        Ok(())
    }
    /// Deferred restoration after a typed domain-off proof. Only the observed
    /// enable bit can change; no polling loop or voltage write is introduced.
    pub fn poll_restore(
        &mut self,
        r: &mut impl Registers,
        now: u64,
        _closed: &crate::gpu::power::Closed,
    ) -> Result<bool, Error> {
        self.ready = false;
        let Some(original) = self.original else {
            return Ok(true);
        };
        let state = self.restoration.get_or_insert(Restoration {
            phase: 0,
            began: now,
            transfer: None,
            failed: None,
        });
        if let Some(error) = state.failed {
            return Err(error);
        }
        let result = state.poll(r, now, original);
        if let Err(error) = result {
            state.failed = Some(error);
        }
        if result == Ok(true) {
            self.original = None;
        }
        result
    }
}

impl Restoration {
    fn poll(&mut self, r: &mut impl Registers, now: u64, original: u16) -> Result<bool, Error> {
        if now.wrapping_sub(self.began) > 13_000_000 / 2 {
            return Err(Error::Timeout);
        }
        use super::transaction::Transaction;
        let transfer = self.transfer.get_or_insert_with(|| match self.phase {
            0 => Transaction::read(8, now),
            1 | 3 => Transaction::read(0x1146, now),
            2 => Transaction::write(0x1146, original, now),
            _ => Transaction::read(0x1162, now),
        });
        let Some(value) = transfer.poll(r, now)? else {
            return Ok(false);
        };
        self.transfer = None;
        match self.phase {
            0 if value != 0x5640 => return Err(Error::Identity),
            1 if value & !1 != original & !1 => return Err(Error::Identity),
            3 if value != original => return Err(Error::Transport),
            4 if value & 1 == 0 => return Ok(true),
            4 => return Ok(false),
            _ => {}
        }
        self.phase += 1;
        Ok(false)
    }
}
