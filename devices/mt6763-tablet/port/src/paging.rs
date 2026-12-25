//! T40 port: immutable EL1 identity tables with exact 4 KiB leaves.
//! A builder for already-owned resources, not a firmware reservation allocator.
//! No live table updates, broad block mappings, EL0 mappings or memory aliases.
use crate::Error;
use gen_boot::Region;

pub const PAGE: u64 = 4096;
pub const LIMIT: u64 = 1 << 32;
pub const MAIR: u64 = 0x44_ff_00; // Device-nGnRnE, normal WB, normal NC
pub const TCR: u64 = 32 | (1 << 8) | (1 << 10) | (3 << 12) | (1 << 23) | (2 << 30);
const ADDRESS: u64 = 0xffff_f000;
const AF: u64 = 1 << 10;
const RO: u64 = 1 << 7;
const PXN: u64 = 1 << 53;
const UXN: u64 = 1 << 54;
const MAX_SPANS: usize = 32;
const MAX_TABLES: usize = 96;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Code,
    ReadOnly,
    Data,
    Framebuffer,
    Device,
}

impl Access {
    fn flags(self) -> u64 {
        let memory = match self {
            Self::Device => 0,
            Self::Framebuffer => (2 << 2) | (3 << 8),
            _ => (1 << 2) | (3 << 8),
        };
        let permissions = match self {
            Self::Code => RO,
            Self::ReadOnly => RO | PXN,
            _ => PXN,
        };
        3 | AF | UXN | memory | permissions // AP[1]=0: EL0 always denied
    }
}

#[derive(Clone, Copy)]
struct Span {
    region: Region,
    access: Option<Access>,
}

pub struct Plan {
    spans: [Option<Span>; MAX_SPANS],
    count: usize,
}

impl Default for Plan {
    fn default() -> Self {
        Self::new()
    }
}

impl Plan {
    pub const fn new() -> Self {
        Self {
            spans: [None; MAX_SPANS],
            count: 0,
        }
    }

    pub fn map(&mut self, region: Region, access: Access) -> Result<(), Error> {
        self.insert(region, Some(access))
    }

    /// Firmware reservations and guard pages can be registered before OR after
    /// mappings. A conflicting request fails without replacing the old plan.
    pub fn exclude(&mut self, region: Region) -> Result<(), Error> {
        self.insert(region, None)
    }

    fn insert(&mut self, region: Region, access: Option<Access>) -> Result<(), Error> {
        checked(region)?;
        if self.count == MAX_SPANS {
            return Err(Error::Limit);
        }
        if self.iter().any(|span| overlap(span.region, region)) {
            return Err(Error::Conflict);
        }
        self.spans[self.count] = Some(Span { region, access });
        self.count += 1;
        Ok(())
    }

    fn iter(&self) -> impl Iterator<Item = Span> + '_ {
        self.spans[..self.count].iter().flatten().copied()
    }

    /// Build offline into exclusively owned, physically contiguous table pages.
    /// `physical_base` must be the real address when activating these tables.
    /// Failure is transactional: storage is not touched until all checks pass.
    pub fn build<'a>(
        &self,
        storage: &'a mut [Table],
        physical_base: u64,
    ) -> Result<Tables<'a>, Error> {
        if storage.is_empty() || storage.len() > MAX_TABLES {
            return Err(Error::Limit);
        }
        let arena = Region::new(physical_base, storage.len() as u64 * PAGE)?;
        checked(arena)?;
        if !self
            .iter()
            .any(|span| span.access == Some(Access::Data) && span.region.contains(arena))
        {
            return Err(Error::Conflict);
        }
        let mut l2 = [false; 4];
        let mut l3 = [false; 2048];
        for span in self.iter().filter(|span| span.access.is_some()) {
            let first = (span.region.start >> 21) as usize;
            let last = ((span.region.start + span.region.size - 1) >> 21) as usize;
            for chunk in first..=last {
                l2[chunk >> 9] = true;
                l3[chunk] = true;
            }
        }
        let required =
            1 + l2.iter().filter(|&&used| used).count() + l3.iter().filter(|&&used| used).count();
        if required > storage.len() {
            return Err(Error::Limit);
        }
        for table in storage.iter_mut() {
            table.entries.fill(0);
        }
        let mut next = 1;
        for (gigabyte, &needed) in l2.iter().enumerate() {
            if !needed {
                continue;
            }
            let second = next;
            next += 1;
            storage[0].entries[gigabyte] = (physical_base + second as u64 * PAGE) | 3;
            for slot in 0..512 {
                if l3[gigabyte * 512 + slot] {
                    storage[second].entries[slot] = (physical_base + next as u64 * PAGE) | 3;
                    next += 1;
                }
            }
        }
        for span in self.iter() {
            let Some(access) = span.access else {
                continue;
            };
            for address in
                (span.region.start..span.region.start + span.region.size).step_by(PAGE as usize)
            {
                let second = ((storage[0].entries[(address >> 30) as usize] & ADDRESS)
                    - physical_base)
                    / PAGE;
                let third = ((storage[second as usize].entries[((address >> 21) & 511) as usize]
                    & ADDRESS)
                    - physical_base)
                    / PAGE;
                storage[third as usize].entries[((address >> 12) & 511) as usize] =
                    address | access.flags();
            }
        }
        Ok(Tables {
            pages: &storage[..required],
            physical_base,
        })
    }
}

/// Only the builder can modify descriptors. The page array has the alignment
/// and stride required by the CPU; metadata never shares a descriptor page.
#[repr(C, align(4096))]
#[derive(Clone, PartialEq, Eq)]
pub struct Table {
    entries: [u64; 512],
}

impl Table {
    pub const ZERO: Self = Self { entries: [0; 512] };
}

pub struct Tables<'a> {
    pages: &'a [Table],
    physical_base: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Translation {
    pub physical_address: u64,
    pub read_only: bool,
    pub executable: bool,
    pub el0_accessible: bool,
    pub attribute_index: u8,
}

impl Tables<'_> {
    pub fn root_address(&self) -> u64 {
        self.physical_base
    }
    pub fn used_pages(&self) -> usize {
        self.pages.len()
    }

    /// Independent software walk for diagnostics. Hardware tests also exercise
    /// these descriptors via AT, real stores, reads and instruction aborts.
    pub fn translate(&self, address: u64) -> Option<Translation> {
        if address >= LIMIT {
            return None;
        }
        let second = self.child(self.pages[0].entries[(address >> 30) as usize])?;
        let third = self.child(second.entries[((address >> 21) & 511) as usize])?;
        let entry = third.entries[((address >> 12) & 511) as usize];
        if entry & 3 != 3 {
            return None;
        }
        Some(Translation {
            physical_address: (entry & ADDRESS) | (address & (PAGE - 1)),
            read_only: entry & RO != 0,
            executable: entry & PXN == 0,
            el0_accessible: entry & (1 << 6) != 0,
            attribute_index: ((entry >> 2) & 7) as u8,
        })
    }

    fn child(&self, entry: u64) -> Option<&Table> {
        if entry & 3 != 3 {
            return None;
        }
        let offset = (entry & ADDRESS).checked_sub(self.physical_base)?;
        self.pages.get((offset / PAGE) as usize)
    }
}

fn checked(region: Region) -> Result<(), Error> {
    Region::new(region.start, region.size)?;
    if region.start < PAGE
        || region.start + region.size > LIMIT
        || !region.start.is_multiple_of(PAGE)
        || !region.size.is_multiple_of(PAGE)
    {
        return Err(Error::Bounds);
    }
    Ok(())
}

fn overlap(a: Region, b: Region) -> bool {
    a.start < b.start + b.size && b.start < a.start + a.size
}
