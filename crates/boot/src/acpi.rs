//! ACPI 2+ read-only topology discovery. Addresses are interpreted only by
//! the caller's bounds-checked firmware-memory reader. No AML or MMIO access.
use crate::Error;
const HEADER: usize = 36;
const MAX_TABLE: usize = 128 * 1024;

#[derive(Default, Debug, PartialEq, Eq)]
pub struct Topology {
    pub cpus: usize,
    pub io_apics: usize,
    pub local_apic_address: u64,
    pub gsi_zero_io_apic: Option<u32>,
    pub ecam: usize,
    pub iommu: usize,
}

fn checksum(bytes: &[u8]) -> bool {
    bytes.iter().fold(0u8, |sum, &b| sum.wrapping_add(b)) == 0
}

fn le32(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn le64(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())
}

fn table<'a>(
    address: u64,
    read: &impl Fn(u64, usize) -> Result<&'a [u8], Error>,
    remaining: &mut usize,
) -> Result<&'a [u8], Error> {
    let head = read(address, HEADER)?
        .get(..HEADER)
        .ok_or(Error::Truncated)?;
    let len = le32(head, 4) as usize;
    if !(HEADER..=MAX_TABLE).contains(&len) || len > *remaining {
        return Err(Error::Limit);
    }
    let bytes = read(address, len)?.get(..len).ok_or(Error::Truncated)?;
    if !checksum(bytes) {
        return Err(Error::Invalid);
    }
    *remaining -= len;
    Ok(bytes)
}

impl Topology {
    fn madt(&mut self, data: &[u8]) -> Result<(), Error> {
        let mut entries = data.get(44..).ok_or(Error::Truncated)?;
        self.local_apic_address = u64::from(le32(data, 36));
        let mut address_override = false;
        while !entries.is_empty() {
            let &len = entries.get(1).ok_or(Error::Truncated)?;
            if len < 2 {
                return Err(Error::Invalid);
            }
            let (entry, rest) = entries
                .split_at_checked(len as usize)
                .ok_or(Error::Truncated)?;
            match entry[0] {
                0 if len >= 8 => self.cpus += usize::from(le32(entry, 4) & 1 != 0),
                9 if len >= 16 => self.cpus += usize::from(le32(entry, 8) & 1 != 0),
                1 if len >= 12 => {
                    self.io_apics += 1;
                    if le32(entry, 8) == 0
                        && self.gsi_zero_io_apic.replace(le32(entry, 4)).is_some()
                    {
                        return Err(Error::Conflict);
                    }
                }
                5 if len >= 12 => {
                    if address_override {
                        return Err(Error::Conflict);
                    }
                    self.local_apic_address = le64(entry, 4);
                    address_override = true;
                }
                0 | 1 | 5 | 9 => return Err(Error::Truncated),
                _ => {}
            }
            entries = rest;
        }
        Ok(())
    }
    fn dmar(&mut self, data: &[u8]) -> Result<(), Error> {
        let mut entries = data.get(48..).ok_or(Error::Truncated)?;
        while !entries.is_empty() {
            if entries.len() < 4 {
                return Err(Error::Truncated);
            }
            let len = usize::from(u16::from_le_bytes([entries[2], entries[3]]));
            if len < 4 || len > entries.len() {
                return Err(Error::Invalid);
            }
            if entries[..2] == [0, 0] {
                if len < 16 {
                    return Err(Error::Truncated);
                }
                self.iommu += 1;
            }
            entries = &entries[len..];
        }
        Ok(())
    }
    fn mcfg(&mut self, data: &[u8]) -> Result<(), Error> {
        let windows = data.get(44..).ok_or(Error::Truncated)?;
        if windows.is_empty() || !windows.len().is_multiple_of(16) {
            return Err(Error::Invalid);
        }
        for entry in windows.chunks_exact(16) {
            let base = le64(entry, 0);
            if base == 0
                || !base.is_multiple_of(1 << 20)
                || entry[10] > entry[11]
                || base.checked_add((u64::from(entry[11]) + 1) << 20).is_none()
            {
                return Err(Error::Invalid);
            }
            self.ecam += 1;
        }
        Ok(())
    }
}

/// All reads must refer to firmware-owned ACPI memory. Counts describe
/// firmware declarations only. Reserved memory and DMA access are separate.
pub fn discover<'a>(
    rsdp: u64,
    read: impl Fn(u64, usize) -> Result<&'a [u8], Error>,
) -> Result<Topology, Error> {
    let head = read(rsdp, 36)?.get(..36).ok_or(Error::Truncated)?;
    if &head[..8] != b"RSD PTR " || head[15] < 2 || !checksum(&head[..20]) {
        return Err(Error::Invalid);
    }
    let len = le32(head, 20) as usize;
    if !(36..=4096).contains(&len) {
        return Err(Error::Limit);
    }
    if !checksum(read(rsdp, len)?.get(..len).ok_or(Error::Truncated)?) {
        return Err(Error::Invalid);
    }
    let xsdt = le64(head, 24);
    let mut budget = 4 * 1024 * 1024;
    let root = table(xsdt, &read, &mut budget)?;
    let entries = &root[HEADER..];
    if &root[..4] != b"XSDT" || !entries.len().is_multiple_of(8) || entries.len() > 256 * 8 {
        return Err(Error::Invalid);
    }
    let mut topology = Topology::default();
    let mut seen = 0;
    for (i, pointer) in entries.chunks_exact(8).enumerate() {
        let address = le64(pointer, 0);
        if address == 0 || address == xsdt || entries[..i * 8].chunks_exact(8).any(|p| p == pointer)
        {
            return Err(Error::Conflict);
        }
        let data = table(address, &read, &mut budget)?;
        let bit = match &data[..4] {
            b"APIC" => {
                topology.madt(data)?;
                1
            }
            b"MCFG" => {
                topology.mcfg(data)?;
                2
            }
            b"DMAR" => {
                topology.dmar(data)?;
                4
            }
            _ => continue,
        };
        if seen & bit != 0 {
            return Err(Error::Conflict);
        }
        seen |= bit;
    }
    Ok(topology)
}
