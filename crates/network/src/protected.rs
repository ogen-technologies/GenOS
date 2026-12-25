//! Packet transform below the unique socket owner, above its actual link.
//! IP lengths, checksums and framing remain validated. The policy either
//! explicitly admits clear traffic or transforms it; errors never fall back.
//! Fragmented IP and IPv6 extension chains are not reassembled by this adapter.
use crate::resident::LinkMedium;
use core::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use gen_hal::services::{DeviceError, NetworkDevice};
use zeroize::Zeroize;
pub const FRAME_BYTES: usize = 1514;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Malformed,
    Capacity,
    Denied,
    Unavailable,
}
pub struct Packet<'a> {
    pub source: IpAddr,
    pub destination: IpAddr,
    pub protocol: u8,
    pub payload: &'a [u8],
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    Pass,
    Replace { protocol: u8, length: usize },
    Discard,
}
/// Trusted service policy. Inspect transport selectors and generation before
/// touching keys. `Pass` must be explicit; failed authentication returns Err.
/// A policy cannot receive frames recursively or hold external owner borrows.
pub trait Protection {
    fn inbound(&mut self, packet: Packet<'_>, output: &mut [u8]) -> Result<Action, Error>;
    fn outbound(&mut self, packet: Packet<'_>, output: &mut [u8]) -> Result<Action, Error>;
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Counters {
    pub accepted: u64,
    pub rejected: u64,
    pub protected: u64,
}
pub struct Device<D: NetworkDevice, P: Protection> {
    device: D,
    policy: P,
    medium: LinkMedium,
    rx: [u8; FRAME_BYTES],
    tx: [u8; FRAME_BYTES],
    scratch: [u8; FRAME_BYTES],
    counters: Counters,
}
impl<D: NetworkDevice, P: Protection> Device<D, P> {
    pub fn new(device: D, medium: LinkMedium, policy: P) -> Self {
        Self {
            device,
            policy,
            medium,
            rx: [0; FRAME_BYTES],
            tx: [0; FRAME_BYTES],
            scratch: [0; FRAME_BYTES],
            counters: Counters::default(),
        }
    }
    pub const fn counters(&self) -> Counters {
        self.counters
    }
}
impl<D: NetworkDevice, P: Protection> Drop for Device<D, P> {
    fn drop(&mut self) {
        self.rx.zeroize();
        self.tx.zeroize();
        self.scratch.zeroize();
    }
}
impl<D: NetworkDevice, P: Protection> NetworkDevice for Device<D, P> {
    fn address(&self) -> [u8; 6] {
        self.device.address()
    }
    fn can_transmit(&mut self) -> Result<bool, DeviceError> {
        self.device.can_transmit()
    }
    fn receive(&mut self, output: &mut [u8]) -> Result<Option<usize>, DeviceError> {
        output.zeroize();
        self.rx.zeroize();
        self.scratch.zeroize();
        let Some(n) = self.device.receive(&mut self.rx)? else {
            return Ok(None);
        };
        if n > self.rx.len() {
            self.rx.zeroize();
            return Err(DeviceError::Bounds);
        }
        let result = transform(
            &mut self.policy,
            self.medium,
            &self.rx[..n],
            output,
            &mut self.scratch,
            true,
        );
        self.rx.zeroize();
        self.scratch.zeroize();
        match result {
            Ok(n) => {
                self.counters.accepted = self.counters.accepted.saturating_add(1);
                Ok(Some(n))
            }
            Err(_) => {
                output.zeroize();
                self.counters.rejected = self.counters.rejected.saturating_add(1);
                Ok(Some(0))
            }
        }
    }
    fn transmit(&mut self, packet: &[u8]) -> Result<(), DeviceError> {
        self.tx.zeroize();
        self.scratch.zeroize();
        let result = transform(
            &mut self.policy,
            self.medium,
            packet,
            &mut self.tx,
            &mut self.scratch,
            false,
        );
        self.scratch.zeroize();
        let result = match result {
            Ok(n) => {
                let r = self.device.transmit(&self.tx[..n]);
                if r.is_ok() {
                    self.counters.protected = self.counters.protected.saturating_add(1);
                }
                r
            }
            Err(_) => {
                self.counters.rejected = self.counters.rejected.saturating_add(1);
                Err(DeviceError::Failed)
            }
        };
        self.tx.zeroize();
        result
    }
}
struct Header {
    offset: usize,
    bytes: usize,
    end: usize,
    source: IpAddr,
    destination: IpAddr,
    protocol: u8,
    v4: bool,
}
fn parse(frame: &[u8], medium: LinkMedium) -> Result<Option<Header>, Error> {
    let offset = match medium {
        LinkMedium::Ip => 0,
        LinkMedium::Ethernet => {
            let eth = frame.get(..14).ok_or(Error::Malformed)?;
            match u16::from_be_bytes([eth[12], eth[13]]) {
                0x0806 => return Ok(None),
                0x0800 | 0x86dd => 14,
                _ => return Err(Error::Denied),
            }
        }
    };
    let ip = frame.get(offset..).ok_or(Error::Malformed)?;
    match ip.first().map(|v| v >> 4) {
        Some(4) => {
            let h = ip.get(..20).ok_or(Error::Malformed)?;
            let len = usize::from(u16::from_be_bytes([h[2], h[3]]));
            // Options and fragments require a separately admitted reassembly owner.
            if h[0] != 0x45
                || len < 20
                || len > ip.len()
                || len > 1500
                || h[8] == 0
                || checksum(h) != 0
                || u16::from_be_bytes([h[6], h[7]]) & 0xbfff != 0
            {
                return Err(Error::Malformed);
            }
            Ok(Some(Header {
                offset,
                bytes: 20,
                end: offset + len,
                source: IpAddr::V4(Ipv4Addr::new(h[12], h[13], h[14], h[15])),
                destination: IpAddr::V4(Ipv4Addr::new(h[16], h[17], h[18], h[19])),
                protocol: h[9],
                v4: true,
            }))
        }
        Some(6) => {
            let h = ip.get(..40).ok_or(Error::Malformed)?;
            let len = 40 + usize::from(u16::from_be_bytes([h[4], h[5]]));
            if len > ip.len() || len > 1500 || h[7] == 0 || !matches!(h[6], 6 | 17 | 50 | 58) {
                return Err(Error::Malformed);
            }
            let source = <[u8; 16]>::try_from(&h[8..24]).map_err(|_| Error::Malformed)?;
            let destination = <[u8; 16]>::try_from(&h[24..40]).map_err(|_| Error::Malformed)?;
            Ok(Some(Header {
                offset,
                bytes: 40,
                end: offset + len,
                source: IpAddr::V6(Ipv6Addr::from(source)),
                destination: IpAddr::V6(Ipv6Addr::from(destination)),
                protocol: h[6],
                v4: false,
            }))
        }
        _ => Err(Error::Malformed),
    }
}
fn transform<P: Protection>(
    policy: &mut P,
    medium: LinkMedium,
    frame: &[u8],
    output: &mut [u8],
    scratch: &mut [u8],
    inbound: bool,
) -> Result<usize, Error> {
    let Some(h) = parse(frame, medium)? else {
        // Ethernet ARP remains the socket owner's neighbour protocol. It cannot carry
        // an IP or SIP body, and is validated by that owner after this copy.
        output
            .get_mut(..frame.len())
            .ok_or(Error::Capacity)?
            .copy_from_slice(frame);
        return Ok(frame.len());
    };
    let packet = Packet {
        source: h.source,
        destination: h.destination,
        protocol: h.protocol,
        payload: &frame[h.offset + h.bytes..h.end],
    };
    let action = if inbound {
        policy.inbound(packet, scratch)
    } else {
        policy.outbound(packet, scratch)
    }?;
    match action {
        Action::Discard => Err(Error::Denied),
        Action::Pass => {
            output
                .get_mut(..h.end)
                .ok_or(Error::Capacity)?
                .copy_from_slice(&frame[..h.end]);
            Ok(h.end)
        }
        Action::Replace { protocol, length } => {
            if !matches!(protocol, 6 | 17 | 50) || length > scratch.len() {
                return Err(Error::Malformed);
            }
            let ip_len = h.bytes.checked_add(length).ok_or(Error::Capacity)?;
            let len = h.offset + ip_len;
            if ip_len > 1500 || len > output.len() {
                return Err(Error::Capacity);
            }
            output[..h.offset + h.bytes].copy_from_slice(&frame[..h.offset + h.bytes]);
            output[h.offset + h.bytes..len].copy_from_slice(&scratch[..length]);
            let ip = &mut output[h.offset..len];
            if h.v4 {
                ip[2..4].copy_from_slice(&(ip_len as u16).to_be_bytes());
                ip[9] = protocol;
                ip[10..12].fill(0);
                let sum = checksum(&ip[..20]);
                ip[10..12].copy_from_slice(&sum.to_be_bytes());
            } else {
                ip[4..6].copy_from_slice(&(length as u16).to_be_bytes());
                ip[6] = protocol;
            }
            Ok(len)
        }
    }
}
fn checksum(bytes: &[u8]) -> u16 {
    let mut sum = 0u32;
    for pair in bytes.chunks(2) {
        sum += u32::from(pair[0]) << 8 | u32::from(*pair.get(1).unwrap_or(&0));
    }
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}
