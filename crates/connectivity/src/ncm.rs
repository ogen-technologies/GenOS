//! CDC-NCM packet adapter for an already admitted composite USB interface.
//! The USB class owns enumeration/control negotiation and supplies bulk I/O.
//! This adapter implements the real Ethernet packet transport for gen-network.
use crate::wire::ncm::{self, MAX_DATAGRAMS};
use gen_hal::{
    connectivity::{Failure, UsbBulkTransport},
    services::{DeviceError, NetworkDevice},
};
use zeroize::Zeroize;

pub const NTB_BYTES: usize = 4096;
pub const MAX_ETHERNET_BYTES: usize = 1514;

pub struct Network<T: UsbBulkTransport> {
    transport: T,
    mac: [u8; 6],
    receive: [u8; NTB_BYTES],
    transmit: [u8; NTB_BYTES],
    ranges: [(usize, usize); MAX_DATAGRAMS],
    count: usize,
    next: usize,
    sequence: u16,
    active: bool,
}
impl<T: UsbBulkTransport> Network<T> {
    pub fn new(mut transport: T, mac: [u8; 6]) -> Result<Self, Failure> {
        if mac == [0; 6] || mac[0] & 1 != 0 {
            transport.stop();
            return Err(Failure::Invalid);
        }
        Ok(Self {
            transport,
            mac,
            receive: [0; NTB_BYTES],
            transmit: [0; NTB_BYTES],
            ranges: [(0, 0); MAX_DATAGRAMS],
            count: 0,
            next: 0,
            sequence: 0,
            active: true,
        })
    }
    /// Attachment revocation, lock and role changes all call this before giving
    /// endpoints to any other owner. It is safe to repeat and does not allocate.
    pub fn stop(&mut self) {
        if self.active {
            self.transport.stop();
        }
        self.active = false;
        self.receive.zeroize();
        self.transmit.zeroize();
        self.ranges.fill((0, 0));
        self.count = 0;
        self.next = 0;
    }
    fn live(&self) -> Result<(), DeviceError> {
        if self.active {
            Ok(())
        } else {
            Err(DeviceError::Unavailable)
        }
    }
}
impl<T: UsbBulkTransport> Drop for Network<T> {
    fn drop(&mut self) {
        self.stop();
    }
}
impl<T: UsbBulkTransport> NetworkDevice for Network<T> {
    fn address(&self) -> [u8; 6] {
        self.mac
    }
    fn can_transmit(&mut self) -> Result<bool, DeviceError> {
        self.live()?;
        self.transport.can_transmit().map_err(map_error)
    }
    fn receive(&mut self, output: &mut [u8]) -> Result<Option<usize>, DeviceError> {
        self.live()?;
        if self.next == self.count {
            self.receive.zeroize();
            self.count = 0;
            self.next = 0;
            let Some(length) = self
                .transport
                .receive(&mut self.receive)
                .map_err(map_error)?
            else {
                return Ok(None);
            };
            if length > self.receive.len() {
                self.stop();
                return Err(DeviceError::Bounds);
            }
            let ntb =
                ncm::Ntb::decode(&self.receive[..length], MAX_ETHERNET_BYTES).map_err(map_error)?;
            for (index, range) in ntb.datagram_ranges().enumerate() {
                self.ranges[index] = (range.start, range.end);
                self.count += 1;
            }
        }
        if self.next == self.count {
            return Ok(None);
        }
        let (start, end) = self.ranges[self.next];
        let length = end - start;
        if output.len() < length {
            return Err(DeviceError::Bounds);
        }
        output[..length].copy_from_slice(&self.receive[start..end]);
        self.receive[start..end].zeroize();
        self.next += 1;
        Ok(Some(length))
    }
    fn transmit(&mut self, frame: &[u8]) -> Result<(), DeviceError> {
        self.live()?;
        let length = ncm::encode(
            self.sequence,
            &[frame],
            &mut self.transmit,
            MAX_ETHERNET_BYTES,
        )
        .map_err(map_error)?;
        let result = self.transport.transmit(&self.transmit[..length]);
        self.transmit[..length].zeroize();
        match result {
            Ok(true) => {
                // NCM's 16-bit sequence is diagnostic framing, not authority or
                // an AEAD nonce. The wire format explicitly rolls over here.
                self.sequence = self.sequence.wrapping_add(1);
                Ok(())
            }
            Ok(false) => Err(DeviceError::Timeout),
            Err(error) => Err(map_error(error)),
        }
    }
}
fn map_error(error: Failure) -> DeviceError {
    match error {
        Failure::Unavailable | Failure::Disconnected | Failure::Denied => DeviceError::Unavailable,
        Failure::Invalid | Failure::Capacity => DeviceError::Bounds,
        Failure::Timeout | Failure::Busy => DeviceError::Timeout,
        _ => DeviceError::Failed,
    }
}
