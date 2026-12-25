//! One nonblocking JM job on the measured G71, within an already owned AS/power
//! lease. No allocation, power change, descriptor access, IRQ or polling loop.
//! DONE alone is not a memory fence: the enclosing owner must drain/clean GPU
//! caches before CPU inspection, display publication or descriptor reuse.
use super::{
    job_event::Slot,
    memory::{Error, Register, Registers},
    scene::packets::Pass,
};

const DEADLINE: u64 = 6_500_000; // qualified 500 ms at 13 MHz, including IRQ delivery
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    New,
    Prepared,
    Running,
    Idle,
    Complete,
    Faulted,
}

pub struct Job {
    slot: Slot,
    head: u32,
    config: u32,
    state: State,
    started: u64,
    last_tick: u64,
    may_run: bool,
}

fn read(bus: &mut impl Registers, offset: u16) -> Result<u32, Error> {
    match bus.read(Register::named(offset))? {
        u32::MAX => Err(Error::Transport),
        value => Ok(value),
    }
}
fn expect(bus: &mut impl Registers, offset: u16, value: u32) -> Result<(), Error> {
    if read(bus, offset)? == value {
        Ok(())
    } else {
        Err(Error::Readback)
    }
}
fn write(bus: &mut impl Registers, offset: u16, value: u32) -> Result<(), Error> {
    bus.write(Register::named(offset), value)
}
impl Job {
    /// Command heads are restricted to the currently qualified public batches.
    /// Future scene arenas need a separate typed, validated descriptor owner;
    /// this constructor does not accept application or physical pointers.
    pub fn new(slot: Slot, head: u64, index: usize, first_chain: bool) -> Result<Self, Error> {
        let allowed = match slot {
            Slot::Fragment => matches!(head, 0x100000 | 0x100040 | 0x100080 | 0x1001c0),
            Slot::Vertex => matches!(head, 0x100000 | 0x100040 | 0x1000c0 | 0x100100),
        };
        if !allowed || index >= 3 {
            return Err(Error::Precondition);
        }
        Ok(Self::with_head(
            slot,
            head as u32,
            index.is_multiple_of(2) == first_chain,
        ))
    }

    pub(super) fn for_pass(slot: Slot, pass: Pass, chain: bool) -> Result<Self, Error> {
        let head = match slot {
            Slot::Fragment => pass.fragment_head(),
            Slot::Vertex => pass.geometry_head().ok_or(Error::Precondition)?,
        };
        if head == 0 || !head.is_multiple_of(64) {
            return Err(Error::Precondition);
        }
        Ok(Self::with_head(slot, head, chain))
    }

    fn with_head(slot: Slot, head: u32, chain: bool) -> Self {
        Self {
            slot,
            head,
            config: if chain { 0x83b00 } else { 0x83300 },
            state: State::New,
            started: 0,
            last_tick: 0,
            may_run: false,
        }
    }
    fn latch<T>(&mut self, result: Result<T, Error>) -> Result<T, Error> {
        if result.is_err() {
            self.state = State::Faulted;
        }
        result
    }
    pub const fn may_be_running(&self) -> bool {
        self.may_run
    }
    pub const fn slot(&self) -> Slot {
        self.slot
    }
    pub const fn complete(&self) -> bool {
        matches!(self.state, State::Complete)
    }

    /// Bounded register preparation, before the caller arms its fresh IRQ ticket.
    /// No START write and therefore no rendering publication occurs here.
    pub fn prepare(&mut self, bus: &mut impl Registers) -> Result<(), Error> {
        if self.state != State::New {
            return Err(Error::Precondition);
        }
        let result = (|| {
            let o = self.slot.offset();
            for reg in [0x1000, 0x1008, 0x2008, 0x1010, 0x1860 + o] {
                expect(bus, reg, 0)?;
            }
            for (reg, value) in [
                (0x1840, self.head),
                (0x1844, 0),
                (0x1850, 3),
                (0x1854, 0),
                (0x1858, self.config),
                (0x1870, 0),
            ] {
                write(bus, reg + o, value)?;
            }
            expect(bus, 0x1840 + o, self.head)?;
            expect(bus, 0x1844 + o, 0)?;
            let observed = read(bus, 0x1858 + o)?;
            // The measured priority hint reads as zero on 60a00002; every
            // other bit remains exact, as in the qualified boot protocol.
            if observed != self.config && observed != self.config & !0x80000 {
                return Err(Error::Readback);
            }
            Ok(())
        })();
        self.latch(result)?;
        self.state = State::Prepared;
        Ok(())
    }

    /// Caller has published descriptors and armed its completion source. Intent
    /// is retained before START, even if the bus loses the acknowledgement.
    pub fn commit(&mut self, bus: &mut impl Registers, now: u64) -> Result<(), Error> {
        if self.state != State::Prepared {
            return Err(Error::Precondition);
        }
        self.started = now;
        self.last_tick = now;
        self.may_run = true;
        self.state = State::Running;
        let result = write(bus, 0x1860 + self.slot.offset(), 1);
        self.latch(result)
    }

    /// One bounded check, at most seven reads on success; no wait or sleep.
    /// Called by the scheduler on IRQ/deadline. The caller independently checks
    /// CPU IRQ delivery before `acknowledge`; neither proof substitutes for it.
    pub fn poll(&mut self, bus: &mut impl Registers, now: u64) -> Result<bool, Error> {
        if !matches!(self.state, State::Running | State::Idle) {
            return Err(Error::Precondition);
        }
        let result = (|| {
            if now < self.last_tick {
                return Err(Error::Clock);
            }
            if now - self.started >= DEADLINE {
                return Err(Error::Timeout);
            }
            self.last_tick = now;
            if read(bus, 0x20)? & 0x81 != 0 || read(bus, 0x2000)? != 0 {
                return Err(Error::Fault);
            }
            let raw = read(bus, 0x1000)?;
            if raw & 0x70000 != 0 {
                return Err(Error::Fault);
            }
            if raw != 0 && raw != self.slot.done() {
                return Err(Error::Readback);
            }
            if raw & self.slot.mask() != self.slot.done() {
                return Ok(false);
            }
            expect(bus, 0x1008, 0)?;
            expect(bus, 0x1860 + self.slot.offset(), 0)?;
            expect(bus, 0x1010, 0)?;
            expect(bus, 0x1824 + self.slot.offset(), 0)?;
            Ok(true)
        })();
        let done = self.latch(result)?;
        if done {
            self.state = State::Idle;
            self.may_run = false;
        }
        Ok(done)
    }

    /// Called only after the IRQ owner retires its matching CPU event. A lost
    /// acknowledgement cannot report completion or permit another publication.
    pub fn acknowledge(&mut self, bus: &mut impl Registers) -> Result<(), Error> {
        if self.state != State::Idle {
            return Err(Error::Precondition);
        }
        let result = write(bus, 0x1004, self.slot.done()).and_then(|()| expect(bus, 0x1000, 0));
        self.latch(result)?;
        self.state = State::Complete;
        Ok(())
    }
}
const _: () = assert!(core::mem::size_of::<Job>() <= 48);
