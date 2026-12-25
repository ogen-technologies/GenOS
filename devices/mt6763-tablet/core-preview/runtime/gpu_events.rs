//! Shared boot-only ownership of a GPU JOB/MMU level source and ticket mailbox.
//! ISR masks and publishes; only the controller acknowledges the peripheral.
use super::spi_route::{Bus, PolarityBus};
use core::{
    arch::asm,
    sync::atomic::{AtomicBool, Ordering},
};
use ogen_t40_port::gpu::{
    dma::Completion,
    irq::{self, Lease, Security},
    job_event::{Mailbox, Slot},
    memory::Error,
    polarity::{self, Line, Polarity},
};

pub struct Owner {
    line: Line,
    owned: AtomicBool,
    closed: AtomicBool,
    events: Mailbox,
    vertex: bool,
    raster: bool,
}
impl Owner {
    pub const fn new(line: Line) -> Self {
        assert!(matches!(line, Line::Job | Line::Mmu));
        Self {
            line,
            owned: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            events: Mailbox::new(),
            vertex: false,
            raster: false,
        }
    }
    pub const fn new_vertex() -> Self {
        let mut owner = Self::new(Line::Job);
        owner.vertex = true;
        owner
    }
    pub const fn new_raster() -> Self {
        let mut owner = Self::new_vertex();
        owner.raster = true;
        owner
    }
    fn raw_offset(&self) -> usize {
        if self.line == Line::Job {
            0x1000
        } else {
            0x2000
        }
    }
    fn read(&self, relative: usize) -> u32 {
        unsafe { crate::arch::aarch64::mmio::read32(0x13040000 + self.raw_offset() + relative) }
    }
    fn mask(&self, value: u32) {
        assert!(matches!(value, 0 | 0x10001) || (self.vertex && value == 0x20002));
        unsafe { crate::arch::aarch64::mmio::write32(0x13040008 + self.raw_offset(), value) };
        crate::arch::aarch64::mmio::barrier();
    }
    pub fn safe_to_close(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }
    pub fn interrupt(&self, id: u32) -> bool {
        if id != self.line.intid() || !self.owned.load(Ordering::Acquire) {
            return false;
        }
        let status = self.read(12);
        self.mask(0);
        self.events.interrupt(status);
        true
    }
    pub fn run<R>(&self, action: impl FnOnce(&mut Witness<'_>) -> (R, bool)) -> Option<R> {
        let daif: u64;
        let mpidr: u64;
        unsafe {
            asm!("mrs {}, daif",out(reg) daif,options(nomem,nostack));
            asm!("mrs {}, mpidr_el1",out(reg) mpidr,options(nomem,nostack));
        }
        if daif & 0x80 != 0 || mpidr & 0xff00ffffff != 0 || self.owned.swap(true, Ordering::AcqRel)
        {
            return None;
        }
        let mut bus = Bus::new(self.line);
        let mut source = Source {
            owner: self,
            polarity: Polarity::new(self.line),
            bus: PolarityBus::new(self.line),
            touched: false,
        };
        let mut route = Lease::new(self.line.intid(), Security::TwoWorlds).unwrap();
        let mut error = {
            let _guard = crate::scheduler::InterruptGuard::new();
            route
                .prepare_level(&mut bus, &mut source)
                .err()
                .map_or(0, |e| e as u8)
        };
        let result = if error == 0 {
            let (result, verified) = action(&mut Witness {
                owner: self,
                ticket: 0,
            });
            let expected = if self.line == Line::Job { 6 } else { 2 };
            if !verified || self.events.received() != expected || self.events.failed() {
                error = 0x41;
            }
            Some(result)
        } else {
            None
        };
        let original_last = (bus.last_register, bus.last_value);
        let (masked, restored, polarity_restored, restore_error) = {
            let _guard = crate::scheduler::InterruptGuard::new();
            if source.touched {
                self.mask(0);
                self.events.cancel();
            }
            let masked = source.touched && self.read(8) == 0 && self.read(12) == 0;
            let stop = route.stop(&mut bus);
            let restored = stop.is_ok();
            let pol = if restored {
                source.polarity.restore(&mut source.bus)
            } else {
                Err(irq::Error::Busy)
            };
            let restore_error = stop.err().or(pol.err()).map_or(0, |e| e as u8);
            if masked && restored && pol.is_ok() {
                self.owned.store(false, Ordering::Release);
            }
            (masked, restored, pol.is_ok(), restore_error)
        };
        let safe = masked && restored && polarity_restored;
        self.closed.store(safe, Ordering::Release);
        let code = (u32::from(error) << 24)
            | (u32::from(restore_error) << 16)
            | (self.events.received().min(255) << 8)
            | (u32::from(masked) << 1)
            | u32::from(restored && polarity_restored);
        let base = if self.line == Line::Job { 0x2a0 } else { 0x2d0 };
        super::trace::record(
            base,
            u64::from(code),
            if self.raster {
                3
            } else if self.vertex {
                2
            } else {
                1
            },
        );
        super::trace::record(
            base + 1,
            u64::from(self.line.intid()),
            u64::from(self.events.raw()),
        );
        let last = if restore_error != 0 {
            (bus.last_register, bus.last_value)
        } else {
            original_last
        };
        super::trace::record(base + 2, u64::from(last.0), last.1);
        super::trace::record(
            base + 3,
            u64::from(source.polarity.before().unwrap_or(u32::MAX)),
            u64::from(source.polarity.configured().unwrap_or(u32::MAX)),
        );
        super::trace::record(
            base + 4,
            polarity::ADDRESS as u64,
            u64::from(polarity_restored),
        );
        super::trace::record(base + 5, u64::from(self.events.failed()), u64::from(safe));
        result
    }
}
struct Source<'a> {
    owner: &'a Owner,
    polarity: Polarity,
    bus: PolarityBus,
    touched: bool,
}
impl irq::LevelSource for Source<'_> {
    fn quiesce(&mut self) -> Result<(), irq::Error> {
        if self.owner.read(0) != 0 || self.owner.read(8) != 0 {
            return Err(irq::Error::Busy);
        }
        let jobs = unsafe { crate::arch::aarch64::mmio::read32(0x13041010) };
        if jobs != 0 {
            return Err(irq::Error::Busy);
        }
        self.touched = true;
        self.owner.mask(0);
        if self.owner.read(8) != 0 || self.owner.read(12) != 0 {
            return Err(irq::Error::Readback);
        }
        self.polarity.configure(&mut self.bus)
    }
}
pub struct Witness<'a> {
    owner: &'a Owner,
    ticket: u32,
}
impl Completion for Witness<'_> {
    fn arm(&mut self) -> Result<(), Error> {
        self.arm_slot(Slot::Fragment)
    }
    fn arm_slot(&mut self, slot: Slot) -> Result<(), Error> {
        let _guard = crate::scheduler::InterruptGuard::new();
        if (slot == Slot::Vertex && !self.owner.vertex)
            || !self.owner.owned.load(Ordering::Acquire)
            || self.owner.read(0) != 0
            || self.owner.read(8) != 0
        {
            return Err(Error::Precondition);
        }
        self.ticket = self.owner.events.arm_slot(slot)?;
        self.owner.mask(slot.mask());
        if self.owner.read(8) != slot.mask() {
            return Err(Error::Readback);
        }
        Ok(())
    }
    fn ready(&mut self) -> Result<bool, Error> {
        self.owner.events.ready(self.ticket)
    }
    fn retire(&mut self) -> Result<(), Error> {
        let _guard = crate::scheduler::InterruptGuard::new();
        if self.owner.read(8) != 0 || self.owner.read(12) != 0 {
            return Err(Error::Readback);
        }
        self.owner.events.retire(self.ticket)
    }
    fn cancel(&mut self) -> Result<(), Error> {
        let _guard = crate::scheduler::InterruptGuard::new();
        self.owner.mask(0);
        self.owner.events.cancel();
        if self.owner.read(8) != 0 || self.owner.read(12) != 0 {
            return Err(Error::Readback);
        }
        Ok(())
    }
}
