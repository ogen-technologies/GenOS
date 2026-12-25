//! GSL raw protocol observed in this board's exact original driver. This is
//! bounded volatile firmware loading and raw input. Coordinate processing must
//! still be verified before connecting it to UI.
use zeroize::{Zeroize, Zeroizing};

pub const ADDRESS: u8 = 0x40;
pub const MAX_CONTACTS: usize = 10;
pub const PACKET_BYTES: usize = 4 + 4 * MAX_CONTACTS;
pub const DATA: u8 = 0x80;
pub const READY: u32 = 0x5a5a5a5a;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Transport,
    FirmwareUnavailable,
    IdentityUnavailable,
    Malformed,
    ChangedDuringRead,
}

/// One privileged bus owner, restricted to the board's validated 7-bit 0x40
/// address. Each transaction must have its own finite hardware deadline.
pub trait Registers {
    fn read(&mut self, register: u8, output: &mut [u8]) -> Result<(), Error>;
}

/// Board-owned boot operations. The delay and each write must be bounded;
/// implementations must service a watchdog only while actual work progresses.
pub trait BootRegisters: Registers {
    fn write(&mut self, register: u8, data: &[u8]) -> Result<(), Error>;
    fn delay_ms(&mut self, milliseconds: u32) -> Result<(), Error>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TestOrder {
    ReadWriteRead,
    WriteRead,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TestFailure {
    /// 1: initial read, 2: write, 3: readback, 4: readback mismatch.
    pub phase: u8,
    pub error: Error,
    pub observed: Option<u8>,
}

/// The original driver's F0/12 volatile-register self-test. A diagnostic may
/// start with the write to distinguish mode changes from write transport.
/// Require actual readback; a successful read alone never validates writes.
pub fn register_test(bus: &mut impl BootRegisters, order: TestOrder) -> Result<(), TestFailure> {
    let mut value = [0];
    let fail = |phase, error| TestFailure {
        phase,
        error,
        observed: None,
    };
    if order == TestOrder::ReadWriteRead {
        bus.read(0xf0, &mut value).map_err(|e| fail(1, e))?;
        bus.delay_ms(2).map_err(|e| fail(1, e))?;
    }
    bus.write(0xf0, &[0x12]).map_err(|e| fail(2, e))?;
    bus.delay_ms(2).map_err(|e| fail(2, e))?;
    bus.read(0xf0, &mut value).map_err(|e| fail(3, e))?;
    if value[0] != 0x12 {
        return Err(TestFailure {
            phase: 4,
            error: Error::Malformed,
            observed: Some(value[0]),
        });
    }
    Ok(())
}

/// Exact board microcode is verified by the host build. This validates the
/// entire record format before any controller write; only SRAM page/data
/// registers from the original table can be used. No OS code is taken from it.
pub fn load(bus: &mut impl BootRegisters, firmware: &[u8]) -> Result<(), Error> {
    if firmware.is_empty() || !firmware.len().is_multiple_of(8) || firmware.len() > 4851 * 8 {
        return Err(Error::Malformed);
    }
    let mut page = false;
    for record in firmware.chunks_exact(8) {
        let register = u32::from_le_bytes(record[..4].try_into().unwrap());
        if register == 0xf0 {
            page = true;
        } else if !page || register > 0x7c || register % 4 != 0 {
            return Err(Error::Malformed);
        }
    }
    for (register, value, delay) in [(0xe0, 0x88, 20), (0x80, 3, 5), (0xe4, 4, 5), (0xe0, 0, 20)] {
        bus.write(register, &[value])?;
        bus.delay_ms(delay)?;
    }
    reset(bus)?;
    for record in firmware.chunks_exact(8) {
        bus.write(record[0], &record[4..])?;
    }
    bus.write(0xe0, &[0])?;
    bus.delay_ms(10)?;
    reset(bus)?;
    bus.write(0xe0, &[0])?;
    bus.delay_ms(40)?;
    let mut status = [0; 4];
    bus.read(0xb0, &mut status)?;
    if u32::from_le_bytes(status) != READY {
        return Err(Error::FirmwareUnavailable);
    }
    Ok(())
}
fn reset(bus: &mut impl BootRegisters) -> Result<(), Error> {
    bus.write(0xe0, &[0x88])?;
    bus.delay_ms(20)?;
    bus.write(0xe4, &[4])?;
    bus.delay_ms(10)?;
    bus.write(0xbc, &[0; 4])?;
    bus.delay_ms(10)?;
    // Exact board reset_chip tail, including its volatile controller setup.
    // This is separate from the firmware table and never accesses flash.
    bus.write(0xf0, &0x01fe0000u32.to_le_bytes())?;
    bus.write(0x78, &0x80000005u32.to_le_bytes())?;
    bus.delay_ms(5)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub chip_id: u32,
    pub heartbeat: u32,
}

pub fn probe(bus: &mut impl Registers) -> Result<Snapshot, Error> {
    let mut value = [0u8; 4];
    bus.read(0xb0, &mut value)?;
    if u32::from_le_bytes(value) != READY {
        return Err(Error::FirmwareUnavailable);
    }
    bus.read(0xfc, &mut value)?;
    let chip_id = u32::from_le_bytes(value);
    if matches!(chip_id, 0 | u32::MAX) {
        return Err(Error::IdentityUnavailable);
    }
    bus.read(0xb4, &mut value)?;
    Ok(Snapshot {
        chip_id,
        heartbeat: u32::from_le_bytes(value),
    })
}

/// Raw sensor coordinates. The high x nibble is only a hardware hint: this
/// board's original driver also runs a software contact-processing algorithm.
/// Do not assume the hints form stable IDs or that raw coordinates are pixels.
#[derive(Clone, Copy)]
pub struct Contact {
    pub x: u16,
    pub y: u16,
    pub id_hint: u8,
}
impl Contact {
    const ZERO: Self = Self {
        x: 0,
        y: 0,
        id_hint: 0,
    };

    /// Native observation plus the exact original contact algorithm: bit14
    /// is not a coordinate and must not become a false touch by masking it.
    /// Only the proven bit15-insensitive coordinate subset is accepted here.
    pub fn sensor_coordinates(&self) -> Option<(u16, u16)> {
        let y = self.y & 0x7fff;
        (self.x <= 4095 && y <= 4095).then_some((self.x, y))
    }
}

/// No Debug/export/logging implementation. Contact positions can reveal input;
/// scratch and stored coordinates are erased when their owner is dropped.
pub struct Frame {
    contacts: [Contact; MAX_CONTACTS],
    count: u8,
}
impl Frame {
    pub fn contacts(&self) -> &[Contact] {
        &self.contacts[..usize::from(self.count)]
    }

    pub fn decode(packet: &[u8]) -> Result<Self, Error> {
        let Some(&count) = packet.first() else {
            return Err(Error::Malformed);
        };
        let used = 4 + usize::from(count) * 4;
        if usize::from(count) > MAX_CONTACTS || packet.len() < used || packet.len() > PACKET_BYTES {
            return Err(Error::Malformed);
        }
        let mut frame = Self {
            contacts: [Contact::ZERO; MAX_CONTACTS],
            count,
        };
        for (contact, bytes) in frame.contacts[..usize::from(count)]
            .iter_mut()
            .zip(packet[4..used].chunks_exact(4))
        {
            *contact = Contact {
                x: u16::from_le_bytes([bytes[2], bytes[3] & 15]),
                y: u16::from_le_bytes([bytes[0], bytes[1]]),
                id_hint: bytes[3] >> 4,
            };
        }
        Ok(frame)
    }

    /// Matches the observed header + 8-byte pair reads, avoiding DMA entirely.
    /// A second header rejects detected changes across the chunked snapshot;
    /// hardware atomicity is not claimed when an identical header is reused.
    pub fn read(bus: &mut impl Registers) -> Result<Self, Error> {
        let mut packet = Zeroizing::new([0u8; PACKET_BYTES]);
        bus.read(DATA, &mut packet[..4])?;
        let count = usize::from(packet[0]);
        if count > MAX_CONTACTS {
            return Err(Error::Malformed);
        }
        for pair in 0..count.div_ceil(2) {
            let offset = 4 + pair * 8;
            bus.read(DATA + offset as u8, &mut packet[offset..offset + 8])?;
        }
        let mut header = Zeroizing::new([0u8; 4]);
        bus.read(DATA, header.as_mut())?;
        if packet[..4] != header[..] {
            return Err(Error::ChangedDuringRead);
        }
        Self::decode(packet.as_ref())
    }
}
impl Drop for Frame {
    fn drop(&mut self) {
        for contact in &mut self.contacts {
            contact.x.zeroize();
            contact.y.zeroize();
            contact.id_hint.zeroize();
        }
        self.count.zeroize();
    }
}
