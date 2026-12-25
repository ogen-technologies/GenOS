//! Immutable firmware contract. It does not initialize the GIC, UART or clocks.
use crate::Error;
use gen_boot::{Region, be32, fdt::Fdt, reg64};

/// LK's little-endian ATAG_BOOT payload in /chosen, as captured on this unit.
/// The optional fourth word is its boot-reason extension, not another mode.
/// Never derive charge mode from USB presence or an arbitrary bootarg string.
pub fn charge_only_tag(tag: &[u8]) -> Result<bool, Error> {
    if !matches!(tag.len(), 12 | 16)
        || tag[..4] != 3u32.to_le_bytes()
        || tag[4..8] != 0x4100_0802u32.to_le_bytes()
    {
        return Err(Error::Identity);
    }
    let mode = u32::from_le_bytes(tag[8..12].try_into().map_err(|_| Error::Bounds)?);
    match mode {
        0 => Ok(false),
        8 | 9 => Ok(true),
        _ => Err(Error::Identity),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Resources {
    pub ram: Region,
    pub uart: Region,
    pub gic_distributor: Region,
    pub gic_redistributors: Region,
}

impl Resources {
    pub fn inspect(tree: &Fdt<'_>) -> Result<Self, Error> {
        if tree.required("/", "compatible")? != b"mediatek,mt6763\0"
            || tree.required("/memory", "device_type")? != b"memory\0"
            || tree.required("/psci", "method")? != b"smc\0"
            || be32(tree.required("/", "#address-cells")?)? != 2
            || be32(tree.required("/", "#size-cells")?)? != 2
        {
            return Err(Error::Identity);
        }
        let ram = reg64(tree.required("/memory", "reg")?)?;
        if ram != Region::new(0x4000_0000, 0xc000_0000)? {
            return Err(Error::Identity);
        }
        let uart_path = "/apuart0@11002000";
        let gic_path = "/interrupt-controller@40001000";
        if tree.required(uart_path, "compatible")? != b"mediatek,mt6735-uart\0"
            || tree.required(gic_path, "compatible")? != b"arm,gic-v3\0"
        {
            return Err(Error::Identity);
        }
        let uart = tree.required(uart_path, "reg")?;
        let gic = tree.required(gic_path, "reg")?;
        if uart.len() != 48 || gic.len() != 64 {
            return Err(Error::Bounds);
        }
        let resources = Self {
            ram,
            uart: reg64(&uart[..16])?,
            gic_distributor: reg64(&gic[..16])?,
            gic_redistributors: reg64(&gic[16..32])?,
        };
        if resources.uart != Region::new(0x1100_2000, 0x1000)?
            || resources.gic_distributor != Region::new(0x0c00_0000, 0x40000)?
            || resources.gic_redistributors != Region::new(0x0c10_0000, 0x200000)?
        {
            return Err(Error::Identity);
        }
        Ok(resources)
    }
}

/// Values to capture at entry, before changing the CPU state. `sctlr` is the
/// register for the current EL. These checks do not attest cache cleanliness.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntryState {
    pub exception_level: u8,
    pub sctlr: u64,
    pub dtb: Region,
    pub timer_hz: u64,
}

impl EntryState {
    pub fn validate(self, resources: &Resources) -> Result<(), Error> {
        if !matches!(self.exception_level, 1 | 2)
            || self.sctlr & 0b101 != 0 // MMU or data cache enabled
            || !(1_000_000..=1_000_000_000).contains(&self.timer_hz)
        {
            return Err(Error::EntryState);
        }
        if !self.dtb.start.is_multiple_of(8)
            || !(40..=gen_boot::fdt::MAX_BYTES as u64).contains(&self.dtb.size)
            || !resources.ram.contains(self.dtb)
        {
            return Err(Error::Bounds);
        }
        Ok(())
    }
}
