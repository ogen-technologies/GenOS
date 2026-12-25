//! MT6763 level-low lines; exact two-bank DT/original-driver ABI.
//! Only its bit can change; no CIRQ, global GIC or other peripheral configuration.
pub use super::line::Line;
use super::spi::Error;
// Compatibility for GPU control receipts. Other owners use their typed line.
pub const ADDRESS: usize = Line::Control.polarity_address();
pub const BIT: u32 = Line::Control.bit();
pub trait Registers {
    fn read(&mut self) -> Result<u32, Error>;
    fn write(&mut self, value: u32) -> Result<(), Error>;
}
pub struct Polarity {
    line: Line,
    before: Option<u32>,
    configured: Option<u32>,
    changed: bool,
}
impl Default for Polarity {
    fn default() -> Self {
        Self::new(Line::Control)
    }
}
impl Polarity {
    pub const fn new(line: Line) -> Self {
        Self {
            line,
            before: None,
            configured: None,
            changed: false,
        }
    }
    pub fn before(&self) -> Option<u32> {
        self.before
    }
    pub fn configured(&self) -> Option<u32> {
        self.configured
    }
    /// Caller has already claimed an inactive, disabled SPI and masked its
    /// source. DT level-low (8) sets the inversion bit in the saved driver.
    pub fn configure(&mut self, bus: &mut impl Registers) -> Result<(), Error> {
        if self.before.is_some() {
            return Err(Error::Owned);
        }
        let before = bus.read()?;
        self.before = Some(before);
        self.changed = true;
        bus.write(before | self.line.bit())?;
        let after = bus.read()?;
        self.configured = Some(after);
        if after & self.line.bit() == 0 {
            return Err(Error::Readback);
        }
        Ok(())
    }
    /// SPI must be disabled and inactive first. Preserve every other line,
    /// including changes made since acquisition. An interrupted write retains
    /// intent so bounded cleanup can be retried by the owner.
    pub fn restore(&mut self, bus: &mut impl Registers) -> Result<(), Error> {
        if !self.changed {
            return Ok(());
        }
        let saved = self.before.ok_or(Error::Owned)?;
        let current = bus.read()?;
        bus.write((current & !self.line.bit()) | (saved & self.line.bit()))?;
        if bus.read()? & self.line.bit() != saved & self.line.bit() {
            return Err(Error::Readback);
        }
        self.changed = false;
        Ok(())
    }
}
