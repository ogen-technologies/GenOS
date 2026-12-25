//! This board's packed MediaTek tag outranks stale extra video properties.
//! Addresses are accepted only when they agree with the framebuffer reservation.
use gen_boot::{Error, Region, be32, fdt::Fdt, reg64};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Framebuffer {
    pub address: usize,
    pub reserved_bytes: usize,
    pub width: usize,
    pub height: usize,
    pub stride: usize,
    pub buffers: usize,
}

/// Exact diagnostic reservation, independent of display initialization.
pub fn trace_console(tree: &Fdt<'_>) -> Result<Region, Error> {
    const PATH: &str = "/reserved-memory/pstore-reserved-memory@54410000";
    if tree.required(PATH, "compatible")? != b"mediatek,pstore\0"
        || be32(tree.required("/reserved-memory", "#address-cells")?)? != 2
        || be32(tree.required("/reserved-memory", "#size-cells")?)? != 2
        || !tree.required("/reserved-memory", "ranges")?.is_empty()
    {
        return Err(Error::Invalid);
    }
    let reservation = reg64(tree.required(PATH, "reg")?)?;
    let expected = Region::new(0x5441_0000, 0xe0000)?;
    let console = Region::new(0x5449_f000, 0x40000)?;
    if reservation != expected || !reservation.contains(console) {
        return Err(Error::Conflict);
    }
    Ok(console)
}

pub fn framebuffer(tree: &Fdt<'_>) -> Result<Framebuffer, Error> {
    if be32(tree.required("/", "#address-cells")?)? != 2
        || be32(tree.required("/", "#size-cells")?)? != 2
        || be32(tree.required("/reserved-memory", "#address-cells")?)? != 2
        || be32(tree.required("/reserved-memory", "#size-cells")?)? != 2
        || !tree.required("/reserved-memory", "ranges")?.is_empty()
    {
        return Err(Error::Invalid);
    }
    let reservation = reg64(tree.required("/reserved-memory/mblock-5-framebuffer", "reg")?)?;
    let tag = tree.required("/chosen", "atag,videolfb")?;
    if tag.len() < 21 {
        return Err(Error::Truncated);
    }
    let address = u64::from_le_bytes(tag[..8].try_into().unwrap());
    let connected = u32::from_le_bytes(tag[8..12].try_into().unwrap());
    let size = u32::from_le_bytes(tag[16..20].try_into().unwrap()) as u64;
    let end = tag[20..]
        .iter()
        .position(|&b| b == 0)
        .ok_or(Error::Invalid)?;
    if &tag[20..20 + end] != b"jd9365da_h3_hd_dsi_vdo_boe_n91" || connected != 1 {
        return Err(Error::Conflict);
    }
    let region = Region::new(address, size)?;
    if reservation != region
        || !address.is_multiple_of(4096)
        || address + size > 0x1_0000_0000
        || !region.contains(Region::new(address, 3 * 800 * 1280 * 4)?)
    {
        return Err(Error::Conflict);
    }
    Ok(Framebuffer {
        address: address as usize,
        reserved_bytes: size as usize,
        width: 800,
        height: 1280,
        stride: 800,
        buffers: 3,
    })
}
