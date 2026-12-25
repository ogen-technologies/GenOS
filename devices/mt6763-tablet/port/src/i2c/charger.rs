//! Deferred reads and policy-owned writes at this board's charger address.
//! Controller clocks/pins and their exclusive lease remain the BSP's duty.
use super::{Error, Pio, Registers, STATUS, Target, Timing};
use crate::charger_observation::Register;
use crate::eta6963::Change;

/// Cold adoption only, before GIC/timer/UI services. A completed firmware
/// transfer can leave the eight-bit IRQ image and START bit1 set. Only bit0
/// starts a transfer, as in the existing PIO owner. With CPU IRQ/FIQ masked,
/// save the mask, mask the controller before reset, and restore it last. An
/// active transfer, DMA, reset or out-of-width register is never adopted.
#[derive(Clone, Copy)]
pub struct Inherited {
    pub start: u16,
    pub control: u16,
    pub irq_mask: u16,
    pub reset: u16,
}
impl Inherited {
    pub const fn adoptable(self, daif: u64) -> bool {
        daif & 0xc0 == 0xc0
            && self.start & 1 == 0
            && self.start & !3 == 0
            && self.reset == 0
            && self.control != u16::MAX
            && self.control & 4 == 0
            && self.irq_mask & !0xff == 0
    }
}

enum State {
    Idle,
    Waiting { write: bool },
    Failed(Error),
}
pub struct Charger {
    state: State,
    began: u64,
    last: u64,
    polls: u16,
}
impl Charger {
    /// Cold, bounded controller initialization, before normal service cadence.
    /// Uses the existing v1 configuration, without DMA or controller IRQs.
    pub fn init(r: &mut impl Registers) -> Result<Self, Error> {
        // The BSP has admitted the idle image and masked CPU IRQ/FIQ.
        // Mask this controller before its reset, not after it.
        r.write(8, 0)?;
        Pio::init_with(r, Timing::Conservative)?;
        Ok(Self {
            state: State::Idle,
            began: 0,
            last: 0,
            polls: 0,
        })
    }
    pub fn start(
        &mut self,
        r: &mut impl Registers,
        register: Register,
        now: u64,
    ) -> Result<(), Error> {
        match self.state {
            State::Failed(_) => return Err(Error::Failed),
            State::Waiting { .. } => return Err(Error::Busy),
            State::Idle => {}
        }
        let result = Pio::begin_read(r, register as u8, 1, Target::Charger);
        if let Err(error) = result {
            self.state = State::Failed(error);
            return Err(error);
        }
        self.state = State::Waiting { write: false };
        self.began = now;
        self.last = now;
        self.polls = 0;
        Ok(())
    }
    /// Only an ETA policy owner can construct this write. No arbitrary slave,
    /// reset, OTG or BATFET command is introduced by this transport API.
    pub fn start_write(
        &mut self,
        r: &mut impl Registers,
        change: Change,
        now: u64,
    ) -> Result<(), Error> {
        match self.state {
            State::Failed(_) => return Err(Error::Failed),
            State::Waiting { .. } => return Err(Error::Busy),
            State::Idle => {}
        }
        if let Err(error) =
            Pio::begin_write(r, change.register(), &[change.value()], Target::Charger)
        {
            self.state = State::Failed(error);
            return Err(error);
        }
        self.state = State::Waiting { write: true };
        self.began = now;
        self.last = now;
        self.polls = 0;
        Ok(())
    }
    /// At most three samples and one acknowledgement. Pending returns at
    /// once. The 20 ms/4096-call limits use the board's 13 MHz counter.
    pub fn poll(&mut self, r: &mut impl Registers, now: u64) -> Result<Option<u8>, Error> {
        self.poll_kind(r, now, false)
    }
    pub fn poll_write(&mut self, r: &mut impl Registers, now: u64) -> Result<Option<()>, Error> {
        self.poll_kind(r, now, true).map(|done| done.map(|_| ()))
    }
    fn poll_kind(
        &mut self,
        r: &mut impl Registers,
        now: u64,
        write: bool,
    ) -> Result<Option<u8>, Error> {
        match self.state {
            State::Failed(error) => return Err(error),
            State::Idle => return Err(Error::Invalid),
            State::Waiting { write: expected } if write != expected => return Err(Error::Invalid),
            State::Waiting { .. } => {}
        }
        let result = self.step(r, now, write);
        match result {
            Err(error) => self.state = State::Failed(error),
            Ok(Some(_)) => self.state = State::Idle,
            Ok(None) => {}
        }
        result
    }
    fn step(&mut self, r: &mut impl Registers, now: u64, write: bool) -> Result<Option<u8>, Error> {
        if now.wrapping_sub(self.last) > i64::MAX as u64 {
            return Err(Error::Invalid);
        }
        self.last = now;
        self.polls += 1;
        if self.polls > 4096 || now.wrapping_sub(self.began) >= 13_000_000 / 50 {
            return Err(Error::Timeout);
        }
        let status = r.read(STATUS)?;
        if status & 0x0e != 0 {
            return Err(Error::Nack);
        }
        if status & 1 == 0 {
            return Ok(None);
        }
        if r.read(0x30)? >> 4 & 15 != u16::from(!write) {
            return Err(Error::Transport);
        }
        let value = if write { 0 } else { r.read(0)? };
        if value > 255 {
            return Err(Error::Transport);
        }
        r.write(STATUS, 0x1ff)?;
        Ok(Some(value as u8))
    }
}
