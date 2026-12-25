//! Read-only checkpoint of the boot eMMC host. No command, FIFO data read,
//! clock write, card reset or partition access is exposed by this interface.
pub mod pio;

pub const OFFSETS: [u16; 11] = [0, 4, 8, 0x0c, 0x10, 0x14, 0x30, 0x3c, 0x98, 0x110, 0x114];
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Transport,
}
pub trait Registers {
    fn read(&mut self, offset: u16) -> Result<u32, Error>;
}
pub struct Snapshot {
    words: [u32; 11],
}
impl Snapshot {
    pub fn capture(bus: &mut impl Registers) -> Result<Self, Error> {
        let mut words = [0; 11];
        for (value, offset) in words.iter_mut().zip(OFFSETS) {
            *value = bus.read(offset)?;
        }
        Ok(Self { words })
    }
    pub fn words(&self) -> &[u32; 11] {
        &self.words
    }
    pub fn readable(&self) -> bool {
        self.words.iter().any(|v| *v != u32::MAX)
    }
    pub fn clock_stable(&self) -> bool {
        self.readable() && self.words[0] & 0x80 != 0
    }
    pub fn idle(&self) -> bool {
        self.readable() && self.words[7] & 3 == 0 && self.words[8] & 1 == 0
    }
    /// Eligibility for later development, never proof that a card read works.
    pub fn command_candidate(&self) -> bool {
        self.clock_stable() && self.idle() && self.words[0] & 5 == 1
    }
}
