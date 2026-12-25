//! Bounded USB 2.0 descriptor encoding for admitted device functions.
//!
//! The board supplies its assigned identity, endpoint resources and permitted
//! bus power. Encoding does not authorize data access or activate an endpoint.
//! A USB device controller must still implement standard control requests,
//! MTP cancel/reset/status, and NCM control negotiation, alternate settings and
//! notifications before advertising the corresponding function. Change the
//! descriptor set only across a real disconnect/re-enumeration; on revocation,
//! fence and drain the old endpoints before exposing the charge-only set.
//!
//! Wire layouts follow USB 2.0 chapter 9, Still Image Capture 1.0 section 4,
//! and CDC NCM 1.0 section 5. References are published by USB-IF:
//! <https://www.usb.org/document-library/usb-20-specification>,
//! <https://www.usb.org/sites/default/files/usb_still_img10.zip>,
//! <https://www.usb.org/sites/default/files/NCM10_012011.zip>.
//! No descriptor buffer is retained; strings borrow immutable public labels.

use crate::Failure;

pub const DEVICE_LENGTH: usize = 18;
pub const MAX_CONFIGURATION_LENGTH: usize = 124;
pub const MAX_STRING_LENGTH: usize = 254;
pub const MAC_STRING_INDEX: u8 = 4;
const CONFIGURATION_LENGTH: usize = 9;
const MTP_LENGTH: usize = 30;
const NCM_LENGTH: usize = 85;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Speed {
    Full,
    High,
}
impl Speed {
    pub const fn bulk_packet_size(self) -> u16 {
        match self {
            Self::Full => 64,
            Self::High => 512,
        }
    }
    // Both represent 32 ms: FS frames, HS 2^(9-1) microframes.
    const fn interrupt_interval(self) -> u8 {
        match self {
            Self::Full => 32,
            Self::High => 9,
        }
    }
}

/// Syntactic validation cannot prove USB-IF assignment. The board must supply
/// its own assigned VID/PID; this module provides no default identity.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Identity {
    vendor: u16,
    product: u16,
    release_bcd: u16,
}
impl Identity {
    pub fn new(vendor: u16, product: u16, release_bcd: u16) -> Result<Self, Failure> {
        if vendor == 0 || vendor == u16::MAX || (0..4).any(|i| (release_bcd >> (i * 4)) & 15 > 9) {
            return Err(Failure::Invalid);
        }
        Ok(Self {
            vendor,
            product,
            release_bcd,
        })
    }
}

/// Endpoint numbers (1..=15), without the direction bit. IN and OUT may use
/// the same number: they are distinct USB endpoint addresses.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Endpoints {
    bulk_in: u8,
    bulk_out: u8,
    interrupt_in: u8,
}
impl Endpoints {
    pub fn new(bulk_in: u8, bulk_out: u8, interrupt_in: u8) -> Result<Self, Failure> {
        if [bulk_in, bulk_out, interrupt_in]
            .iter()
            .any(|n| !(1..=15).contains(n))
            || bulk_in == interrupt_in
        {
            return Err(Failure::Invalid);
        }
        Ok(Self {
            bulk_in,
            bulk_out,
            interrupt_in,
        })
    }
    pub const fn bulk_in_address(self) -> u8 {
        self.bulk_in | 0x80
    }
    pub const fn bulk_out_address(self) -> u8 {
        self.bulk_out
    }
    pub const fn interrupt_in_address(self) -> u8 {
        self.interrupt_in | 0x80
    }
    const fn addresses(self) -> [u8; 3] {
        [
            self.bulk_in_address(),
            self.bulk_out_address(),
            self.interrupt_in_address(),
        ]
    }
}

/// Minimal NCM 1.0: no optional filtering, statistics, CRC, or address-change
/// capabilities. Segment size includes the Ethernet header, excludes its FCS,
/// and must match the class negotiation and the network adapter's capacity.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Ncm {
    endpoints: Endpoints,
    mac: [u8; 6],
    max_segment_size: u16,
}
impl Ncm {
    pub fn new(endpoints: Endpoints, mac: [u8; 6], max_segment_size: u16) -> Result<Self, Failure> {
        if mac == [0; 6] || mac[0] & 1 != 0 || max_segment_size < 1514 {
            return Err(Failure::Invalid);
        }
        Ok(Self {
            endpoints,
            mac,
            max_segment_size,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Functions {
    /// EP0 only; no interfaces or data endpoints. This is not a power contract.
    ChargeOnly,
    Mtp(Endpoints),
    Ncm(Ncm),
    /// MTP interface 0, NCM control 1 and NCM data 2.
    MtpNcm {
        mtp: Endpoints,
        ncm: Ncm,
    },
}
impl Functions {
    const fn ncm(self) -> Option<Ncm> {
        match self {
            Self::Ncm(ncm) | Self::MtpNcm { ncm, .. } => Some(ncm),
            _ => None,
        }
    }
    const fn interface_count(self) -> u8 {
        match self {
            Self::ChargeOnly => 0,
            Self::Mtp(_) => 1,
            Self::Ncm(_) => 2,
            Self::MtpNcm { .. } => 3,
        }
    }
}

/// A single supported language. Empty labels are omitted from the device
/// descriptor; index 0 lists the language, 1/2/3 are manufacturer/product/serial,
/// and index 4 is the NCM MAC in twelve uppercase hexadecimal digits.
#[derive(Clone, Copy, Debug)]
pub struct Strings<'a> {
    pub language_id: u16,
    pub manufacturer: &'a str,
    pub product: &'a str,
    pub serial: &'a str,
}

/// Immutable validated plan. All encoders either write the complete descriptor
/// or leave the output untouched. The EP0 owner applies the request's wLength
/// to the successful result, including short initial descriptor reads.
#[derive(Clone, Copy, Debug)]
pub struct DescriptorSet<'a> {
    identity: Identity,
    speed: Speed,
    max_power_units: u8,
    functions: Functions,
    strings: Strings<'a>,
}
impl<'a> DescriptorSet<'a> {
    /// Bus-powered, no remote wakeup; 2 mA units are rounded upward, never
    /// downward. USB 2.0 maximum is 500 mA after configuration. The caller must
    /// enforce its actual electrical budget, including before configuration.
    pub fn new(
        identity: Identity,
        speed: Speed,
        max_power_ma: u16,
        functions: Functions,
        strings: Strings<'a>,
    ) -> Result<Self, Failure> {
        if max_power_ma == 0
            || max_power_ma > 500
            || strings.language_id == 0
            || strings.language_id == u16::MAX
        {
            return Err(Failure::Invalid);
        }
        for value in [strings.manufacturer, strings.product, strings.serial] {
            string_length(value)?;
        }
        if let Functions::MtpNcm { mtp, ncm } = functions
            && mtp
                .addresses()
                .iter()
                .any(|a| ncm.endpoints.addresses().contains(a))
        {
            return Err(Failure::Invalid);
        }
        Ok(Self {
            identity,
            speed,
            max_power_units: max_power_ma.div_ceil(2) as u8,
            functions,
            strings,
        })
    }

    pub const fn configuration_length(&self) -> usize {
        CONFIGURATION_LENGTH
            + match self.functions {
                Functions::ChargeOnly => 0,
                Functions::Mtp(_) => MTP_LENGTH,
                Functions::Ncm(_) => NCM_LENGTH,
                Functions::MtpNcm { .. } => MTP_LENGTH + NCM_LENGTH,
            }
    }

    pub fn encode_device(&self, output: &mut [u8]) -> Result<usize, Failure> {
        let out = output.get_mut(..DEVICE_LENGTH).ok_or(Failure::Capacity)?;
        let [vendor_lo, vendor_hi] = self.identity.vendor.to_le_bytes();
        let [product_lo, product_hi] = self.identity.product.to_le_bytes();
        let [release_lo, release_hi] = self.identity.release_bcd.to_le_bytes();
        // IAD-enabled devices use the USB miscellaneous/common/IAD triplet.
        let class = if self.functions.ncm().is_some() {
            [0xef, 2, 1]
        } else {
            [0, 0, 0]
        };
        out.copy_from_slice(&[
            18,
            1,
            0,
            2,
            class[0],
            class[1],
            class[2],
            64,
            vendor_lo,
            vendor_hi,
            product_lo,
            product_hi,
            release_lo,
            release_hi,
            u8::from(!self.strings.manufacturer.is_empty()),
            if self.strings.product.is_empty() {
                0
            } else {
                2
            },
            if self.strings.serial.is_empty() { 0 } else { 3 },
            1,
        ]);
        Ok(DEVICE_LENGTH)
    }

    pub fn encode_configuration(&self, output: &mut [u8]) -> Result<usize, Failure> {
        self.configuration(self.speed, 2, output)
    }

    /// Only call for controllers supporting BOTH full and high speed. A
    /// full-speed-only controller must STALL the device-qualifier request.
    pub fn encode_device_qualifier(&self, output: &mut [u8]) -> Result<usize, Failure> {
        let out = output.get_mut(..10).ok_or(Failure::Capacity)?;
        let class = if self.functions.ncm().is_some() {
            [0xef, 2, 1]
        } else {
            [0, 0, 0]
        };
        out.copy_from_slice(&[10, 6, 0, 2, class[0], class[1], class[2], 64, 1, 0]);
        Ok(10)
    }

    /// Same controller requirement as `encode_device_qualifier`. Encodes the
    /// other speed's packet sizes/intervals with descriptor type 7.
    pub fn encode_other_speed_configuration(&self, output: &mut [u8]) -> Result<usize, Failure> {
        let other = match self.speed {
            Speed::Full => Speed::High,
            Speed::High => Speed::Full,
        };
        self.configuration(other, 7, output)
    }

    fn configuration(&self, speed: Speed, kind: u8, output: &mut [u8]) -> Result<usize, Failure> {
        let length = self.configuration_length();
        let out = output.get_mut(..length).ok_or(Failure::Capacity)?;
        let [lo, hi] = (length as u16).to_le_bytes();
        let mut writer = Writer { out, at: 0 };
        writer.append(&[
            9,
            kind,
            lo,
            hi,
            self.functions.interface_count(),
            1,
            0,
            0x80,
            self.max_power_units,
        ]);
        match self.functions {
            Functions::ChargeOnly => {}
            Functions::Mtp(endpoints) => writer.mtp(endpoints, speed),
            Functions::Ncm(ncm) => writer.ncm(ncm, 0, speed),
            Functions::MtpNcm { mtp, ncm } => {
                writer.mtp(mtp, speed);
                writer.ncm(ncm, 1, speed);
            }
        }
        debug_assert_eq!(writer.at, length);
        Ok(length)
    }

    /// Index 0 ignores wIndex as required for the language table. Other indices
    /// require the supported language; absent labels and indices are rejected.
    pub fn encode_string(
        &self,
        index: u8,
        language_id: u16,
        output: &mut [u8],
    ) -> Result<usize, Failure> {
        if index == 0 {
            let out = output.get_mut(..4).ok_or(Failure::Capacity)?;
            let [lo, hi] = self.strings.language_id.to_le_bytes();
            out.copy_from_slice(&[4, 3, lo, hi]);
            return Ok(4);
        }
        if language_id != self.strings.language_id {
            return Err(Failure::Unsupported);
        }
        if index == MAC_STRING_INDEX {
            let mac = self.functions.ncm().ok_or(Failure::Unsupported)?.mac;
            let out = output.get_mut(..26).ok_or(Failure::Capacity)?;
            out.fill(0);
            out[0] = 26;
            out[1] = 3;
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            for (i, byte) in mac.into_iter().enumerate() {
                out[2 + i * 4] = HEX[usize::from(byte >> 4)];
                out[4 + i * 4] = HEX[usize::from(byte & 15)];
            }
            return Ok(26);
        }
        let value = match index {
            1 => self.strings.manufacturer,
            2 => self.strings.product,
            3 => self.strings.serial,
            _ => return Err(Failure::Unsupported),
        };
        if value.is_empty() {
            return Err(Failure::Unsupported);
        }
        let length = string_length(value)?;
        let out = output.get_mut(..length).ok_or(Failure::Capacity)?;
        out[0] = length as u8;
        out[1] = 3;
        for (i, unit) in value.encode_utf16().enumerate() {
            out[2 + i * 2..4 + i * 2].copy_from_slice(&unit.to_le_bytes());
        }
        Ok(length)
    }
}

fn string_length(value: &str) -> Result<usize, Failure> {
    // A BMP code point needs at most three UTF-8 bytes per UTF-16 unit.
    // Reject longer input before walking it, keeping validation work bounded.
    if value.len() > 126 * 3 || value.chars().any(char::is_control) {
        return Err(Failure::Invalid);
    }
    let units = value.encode_utf16().count();
    if units > 126 {
        return Err(Failure::Invalid);
    }
    Ok(2 + units * 2)
}

struct Writer<'a> {
    out: &'a mut [u8],
    at: usize,
}
impl Writer<'_> {
    fn append(&mut self, bytes: &[u8]) {
        self.out[self.at..self.at + bytes.len()].copy_from_slice(bytes);
        self.at += bytes.len();
    }
    fn endpoint(&mut self, address: u8, attributes: u8, packet: u16, interval: u8) {
        let [lo, hi] = packet.to_le_bytes();
        self.append(&[7, 5, address, attributes, lo, hi, interval]);
    }
    fn mtp(&mut self, endpoints: Endpoints, speed: Speed) {
        self.append(&[9, 4, 0, 0, 3, 6, 1, 1, 0]);
        self.endpoint(endpoints.bulk_in_address(), 2, speed.bulk_packet_size(), 0);
        self.endpoint(endpoints.bulk_out_address(), 2, speed.bulk_packet_size(), 0);
        self.endpoint(
            endpoints.interrupt_in_address(),
            3,
            28,
            speed.interrupt_interval(),
        );
    }
    fn ncm(&mut self, ncm: Ncm, control: u8, speed: Speed) {
        let data = control + 1;
        self.append(&[8, 11, control, 2, 2, 0x0d, 0, 0]);
        self.append(&[9, 4, control, 0, 1, 2, 0x0d, 0, 0]);
        self.append(&[5, 0x24, 0, 0x20, 1]); // CDC 1.20
        self.append(&[5, 0x24, 6, control, data]);
        let [lo, hi] = ncm.max_segment_size.to_le_bytes();
        self.append(&[
            13,
            0x24,
            0x0f,
            MAC_STRING_INDEX,
            0,
            0,
            0,
            0,
            lo,
            hi,
            0,
            0,
            0,
        ]);
        self.append(&[6, 0x24, 0x1a, 0, 1, 0]); // NCM 1.00, no optional capabilities
        self.endpoint(
            ncm.endpoints.interrupt_in_address(),
            3,
            16,
            speed.interrupt_interval(),
        );
        self.append(&[9, 4, data, 0, 0, 0x0a, 0, 1, 0]);
        self.append(&[9, 4, data, 1, 2, 0x0a, 0, 1, 0]);
        self.endpoint(
            ncm.endpoints.bulk_in_address(),
            2,
            speed.bulk_packet_size(),
            0,
        );
        self.endpoint(
            ncm.endpoints.bulk_out_address(),
            2,
            speed.bulk_packet_size(),
            0,
        );
    }
}
