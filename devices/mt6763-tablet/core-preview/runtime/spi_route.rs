//! Typed register transport shared by exact, independently owned BSP SPI lines.
//! Only an already claimed line's fields may change; no global/group writes.
use ogen_t40_port::interrupts::{
    polarity::{self, Line},
    spi as irq,
};

pub struct Bus {
    line: Line,
    pub last_register: u32,
    pub last_value: u64,
}
impl Bus {
    pub const fn new(line: Line) -> Self {
        Self {
            line,
            last_register: 0,
            last_value: 0,
        }
    }
    fn record(&mut self, offset: u32, value: u64) {
        self.last_register = 0x0c000000 + offset;
        self.last_value = value;
    }
    fn require_id(&self, id: u32) -> Result<(), irq::Error> {
        if id == self.line.intid() {
            Ok(())
        } else {
            Err(irq::Error::Transport)
        }
    }
}
impl irq::Registers for Bus {
    fn read32(&mut self, offset: u32) -> Result<u32, irq::Error> {
        if !self.line.readable(offset) {
            return Err(irq::Error::Transport);
        }
        let value = unsafe { crate::arch::aarch64::mmio::read32(0x0c000000 + offset as usize) };
        self.record(offset, u64::from(value));
        Ok(value)
    }
    fn write32(&mut self, offset: u32, value: u32) -> Result<(), irq::Error> {
        let current = if offset == self.line.configuration() {
            self.read32(offset)?
        } else {
            0
        };
        if !self.line.writable(offset, value, current) {
            return Err(irq::Error::Transport);
        }
        self.record(offset, u64::from(value));
        unsafe { crate::arch::aarch64::mmio::write32(0x0c000000 + offset as usize, value) };
        crate::arch::aarch64::mmio::barrier();
        Ok(())
    }
    fn priority(&mut self, id: u32) -> Result<u8, irq::Error> {
        self.require_id(id)?;
        let offset = 0x400 + id;
        let value = unsafe { core::ptr::read_volatile((0x0c000000 + offset) as *const u8) };
        self.record(offset, u64::from(value));
        Ok(value)
    }
    fn set_priority(&mut self, id: u32, value: u8) -> Result<(), irq::Error> {
        self.require_id(id)?;
        let offset = 0x400 + id;
        self.record(offset, u64::from(value));
        unsafe { core::ptr::write_volatile((0x0c000000 + offset) as *mut u8, value) };
        crate::arch::aarch64::mmio::barrier();
        Ok(())
    }
    fn route(&mut self, id: u32) -> Result<u64, irq::Error> {
        self.require_id(id)?;
        let offset = 0x6000 + id * 8;
        let value = unsafe { core::ptr::read_volatile((0x0c000000 + offset) as *const u64) };
        self.record(offset, value);
        Ok(value)
    }
    fn set_route(&mut self, id: u32, value: u64) -> Result<(), irq::Error> {
        self.require_id(id)?;
        let offset = 0x6000 + id * 8;
        self.record(offset, value);
        unsafe { core::ptr::write_volatile((0x0c000000 + offset) as *mut u64, value) };
        crate::arch::aarch64::mmio::barrier();
        Ok(())
    }
}
pub struct PolarityBus {
    line: Line,
    pub last: u32,
}
impl PolarityBus {
    pub const fn new(line: Line) -> Self {
        Self { line, last: 0 }
    }
}
impl polarity::Registers for PolarityBus {
    fn read(&mut self) -> Result<u32, irq::Error> {
        self.last = unsafe { crate::arch::aarch64::mmio::read32(self.line.polarity_address()) };
        Ok(self.last)
    }
    fn write(&mut self, value: u32) -> Result<(), irq::Error> {
        if (self.read()? ^ value) & !self.line.bit() != 0 {
            return Err(irq::Error::Transport);
        }
        self.last = value;
        unsafe { crate::arch::aarch64::mmio::write32(self.line.polarity_address(), value) };
        crate::arch::aarch64::mmio::barrier();
        Ok(())
    }
}
