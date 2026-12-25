//! Conservative inventory, not an allocator or a replacement kernel MMU.
//! Unknown static reservations are retained. Dynamic reservations prevent
//! production mapping until their actual firmware allocation is established.
use crate::Error;
use gen_boot::{Region, be32, fdt::Fdt, reg64};

const MAX_RESERVATIONS: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reservation<'a> {
    pub name: &'a str,
    pub region: Option<Region>,
}

pub struct Inventory<'a> {
    ram: Region,
    entries: [Option<Reservation<'a>>; MAX_RESERVATIONS],
    length: usize,
    dynamic: usize,
}

impl<'a> Inventory<'a> {
    pub fn inspect(bytes: &'a [u8]) -> Result<Self, Error> {
        let tree = Fdt::new(bytes)?;
        if be32(tree.required("/", "#address-cells")?)? != 2
            || be32(tree.required("/", "#size-cells")?)? != 2
            || be32(tree.required("/reserved-memory", "#address-cells")?)? != 2
            || be32(tree.required("/reserved-memory", "#size-cells")?)? != 2
            || !tree.required("/reserved-memory", "ranges")?.is_empty()
        {
            return Err(Error::Bounds);
        }
        let mut inventory = Self {
            ram: reg64(tree.required("/memory", "reg")?)?,
            entries: [None; MAX_RESERVATIONS],
            length: 0,
            dynamic: 0,
        };
        // Fdt::new has already checked token bounds, depth and terminators. This
        // board-local pass discovers ALL reservation children, not a path list
        // frozen from an earlier firmware version. No common parser API changes.
        let mut cursor = be32(&bytes[16..20])? as usize;
        loop {
            let pair = &bytes[cursor..cursor + 16];
            cursor += 16;
            if pair.iter().all(|&byte| byte == 0) {
                break;
            }
            inventory.push("FDT reserve map", Some(reg64(pair)?))?;
        }
        let strings = be32(&bytes[12..16])? as usize;
        cursor = be32(&bytes[8..12])? as usize;
        let mut depth = 0;
        let mut reserved = false;
        let mut roots = 0;
        let mut names = [""; MAX_RESERVATIONS];
        let mut name_count = 0;
        let mut name = "";
        let mut reg: Option<&[u8]> = None;
        let mut size: Option<&[u8]> = None;
        let mut status: Option<&[u8]> = None;
        loop {
            let token = be32(&bytes[cursor..cursor + 4])?;
            cursor += 4;
            match token {
                1 => {
                    let node = string(bytes, cursor)?;
                    cursor = (cursor + node.len() + 4) & !3;
                    depth += 1;
                    if depth == 2 && node == "reserved-memory" {
                        roots += 1;
                        if roots != 1 {
                            return Err(Error::Conflict);
                        }
                        reserved = true;
                    } else if reserved && depth == 3 {
                        if name_count == names.len() {
                            return Err(Error::Limit);
                        }
                        if names[..name_count].contains(&node) {
                            return Err(Error::Conflict);
                        }
                        names[name_count] = node;
                        name_count += 1;
                        name = node;
                        (reg, size, status) = (None, None, None);
                    } else if reserved && depth > 3 {
                        return Err(Error::Bounds); // untranslated nested bus
                    }
                }
                2 => {
                    if reserved && depth == 3 {
                        if let Some(reg) = reg {
                            if reg.is_empty() || !reg.len().is_multiple_of(16) {
                                return Err(Error::Bounds);
                            }
                            // Even a disabled static node may describe memory
                            // already owned by firmware: never reclaim it here.
                            for pair in reg.chunks_exact(16) {
                                inventory.push(name, Some(reg64(pair)?))?;
                            }
                        } else if status != Some(&b"disabled\0"[..]) {
                            // A missing reg (even missing size) is unresolved.
                            // An alloc-ranges window is NOT the allocated region.
                            inventory.push(name, None)?;
                        }
                    }
                    if depth == 2 {
                        reserved = false;
                    }
                    depth -= 1;
                }
                3 => {
                    let length = be32(&bytes[cursor..cursor + 4])? as usize;
                    let offset = be32(&bytes[cursor + 4..cursor + 8])? as usize;
                    cursor += 8;
                    let value = &bytes[cursor..cursor + length];
                    if reserved && depth == 3 {
                        let destination = match string(bytes, strings + offset)? {
                            "reg" => Some(&mut reg),
                            "size" => Some(&mut size),
                            "status" => Some(&mut status),
                            _ => None,
                        };
                        if let Some(destination) = destination
                            && destination.replace(value).is_some()
                        {
                            return Err(Error::Conflict);
                        }
                    }
                    cursor = (cursor + length + 3) & !3;
                }
                4 => {}
                9 => return Ok(inventory),
                _ => return Err(Error::Bounds),
            }
        }
    }

    fn push(&mut self, name: &'a str, region: Option<Region>) -> Result<(), Error> {
        if self.length == MAX_RESERVATIONS {
            return Err(Error::Limit);
        }
        self.entries[self.length] = Some(Reservation { name, region });
        self.length += 1;
        self.dynamic += usize::from(region.is_none());
        Ok(())
    }

    pub fn reservations(&self) -> impl Iterator<Item = Reservation<'a>> + '_ {
        self.entries[..self.length].iter().flatten().copied()
    }

    pub fn unresolved(&self) -> usize {
        self.dynamic
    }

    /// Review a mapping for an already reserved resource such as scanout.
    /// Rounding a buffer to a large MMU block must not expose neighboring
    /// firmware reservations. This returns a proposal, never a mapping grant.
    pub fn check_owned_mapping(&self, owner: Region, granularity: u64) -> Result<Region, Error> {
        let mapping = self.reserved_mapping(owner, granularity)?;
        if self.dynamic != 0 {
            return Err(Error::UnresolvedReservations);
        }
        Ok(mapping)
    }

    /// Review an exact, already allocated firmware resource for a retained
    /// diagnostic. The caller must independently verify its live handoff.
    /// Unknown dynamic requests are never turned into RAM grants; no rounding,
    /// extension or general allocation is allowed by this narrower operation.
    pub fn check_retained_mapping(&self, owner: Region) -> Result<Region, Error> {
        if !owner.start.is_multiple_of(4096) || !owner.size.is_multiple_of(4096) {
            return Err(Error::Bounds);
        }
        self.reserved_mapping(owner, 4096)
    }

    fn reserved_mapping(&self, owner: Region, granularity: u64) -> Result<Region, Error> {
        Region::new(owner.start, owner.size)?;
        if !granularity.is_power_of_two()
            || !(4096..=0x200000).contains(&granularity)
            || !self.reservations().any(|entry| entry.region == Some(owner))
        {
            return Err(Error::Bounds);
        }
        let start = owner.start & !(granularity - 1);
        let end = (owner.start + owner.size)
            .checked_add(granularity - 1)
            .ok_or(Error::Bounds)?
            & !(granularity - 1);
        let mapping = Region::new(start, end - start)?;
        if !self.ram.contains(mapping) {
            return Err(Error::Bounds);
        }
        if self.reservations().any(|entry| {
            entry
                .region
                .is_some_and(|other| other != owner && overlaps(mapping, other))
        }) {
            return Err(Error::Conflict);
        }
        Ok(mapping)
    }

    /// All intended RAM users must be supplied together: image, DTB, EL0,
    /// stacks, heap and DMA. Success checks declarations, not physical ownership.
    pub fn check_claims(&self, claims: &[Region]) -> Result<(), Error> {
        if claims.is_empty() || claims.len() > MAX_RESERVATIONS {
            return Err(Error::Bounds);
        }
        for (index, &claim) in claims.iter().enumerate() {
            Region::new(claim.start, claim.size)?;
            if !self.ram.contains(claim)
                || !claim.start.is_multiple_of(4096)
                || !claim.size.is_multiple_of(4096)
            {
                return Err(Error::Bounds);
            }
            if claims[..index].iter().any(|&other| overlaps(claim, other))
                || self.reservations().any(|reservation| {
                    reservation
                        .region
                        .is_some_and(|other| overlaps(claim, other))
                })
            {
                return Err(Error::Conflict);
            }
        }
        if self.dynamic != 0 {
            return Err(Error::UnresolvedReservations);
        }
        Ok(())
    }
}

fn overlaps(left: Region, right: Region) -> bool {
    left.start < right.start + right.size && right.start < left.start + left.size
}

fn string(bytes: &[u8], offset: usize) -> Result<&str, Error> {
    let tail = bytes.get(offset..).ok_or(Error::Bounds)?;
    let length = tail
        .iter()
        .position(|&byte| byte == 0)
        .ok_or(Error::Bounds)?;
    core::str::from_utf8(&tail[..length]).map_err(|_| Error::Bounds)
}
