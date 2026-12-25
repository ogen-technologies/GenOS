//! MTK UART0 firmware-console protocol, independent of MMIO and pin/clock setup.
//! Offsets are bytes. An adapter owns the mapped 32-bit registers; tests use RAM.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Transport,
    Configuration,
    Timeout,
    Budget,
}

pub trait Registers {
    fn read(&mut self, offset: u16) -> Result<u32, Error>;
    fn write(&mut self, offset: u16, value: u32) -> Result<(), Error>;
}

/// Preserve firmware line settings. In particular, THR aliases the baud-rate
/// divisor when DLAB is set: never write a character in that configuration.
pub fn transmit(io: &mut impl Registers, byte: u8, polls: u32) -> Result<(), Error> {
    if !(1..=1_000_000).contains(&polls) {
        return Err(Error::Budget);
    }
    let line = io.read(0x0c)?;
    if line & 0x80 != 0 || line & 3 != 3 {
        return Err(Error::Configuration);
    }
    for _ in 0..polls {
        if io.read(0x14)? & 0x20 != 0 {
            return io.write(0, u32::from(byte));
        }
        core::hint::spin_loop();
    }
    Err(Error::Timeout)
}
