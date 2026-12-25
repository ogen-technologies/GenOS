//! A snapshot of the firmware map constrains all physical pointer traversal.
//! This image executes once, on the UEFI boot processor, with boot services live.
use core::{mem::size_of, ptr, slice};
use gen_boot::{
    Error,
    acpi::{self, Topology},
};
use r_efi::efi;

#[repr(align(8))]
struct Map([u8; 96 * 1024]);
static mut MAP: Map = Map([0; 96 * 1024]);

pub(super) unsafe fn survey(
    st: &efi::SystemTable,
    bs: &efi::BootServices,
) -> Result<Topology, efi::Status> {
    if st.number_of_table_entries > 256 || st.configuration_table.is_null() {
        return Err(efi::Status::UNSUPPORTED);
    }
    let tables =
        unsafe { slice::from_raw_parts(st.configuration_table, st.number_of_table_entries) };
    let mut roots = tables
        .iter()
        .filter(|t| t.vendor_guid == efi::ACPI_20_TABLE_GUID);
    let rsdp = roots.next().ok_or(efi::Status::NOT_FOUND)?.vendor_table as u64;
    if roots.next().is_some() {
        return Err(efi::Status::DEVICE_ERROR);
    }
    let buffer = unsafe { &raw mut MAP.0 };
    let map = unsafe { &mut *buffer };
    let (mut bytes, mut key, mut stride, mut version) = (map.len(), 0, 0, 0);
    let status = (bs.get_memory_map)(
        &mut bytes,
        map.as_mut_ptr().cast(),
        &mut key,
        &mut stride,
        &mut version,
    );
    if status.is_error() {
        return Err(status);
    }
    if bytes > map.len()
        || stride < size_of::<efi::MemoryDescriptor>()
        || !bytes.is_multiple_of(stride)
        || version != 1
    {
        return Err(efi::Status::UNSUPPORTED);
    }
    let topology = acpi::discover(rsdp, |addr, len| {
        let end = addr.checked_add(len as u64).ok_or(Error::Invalid)?;
        // Identity-map accesses in the pre-boot x86-64 lower canonical half.
        if addr == 0 || end > 1 << 47 {
            return Err(Error::Invalid);
        }
        let allowed = map[..bytes].chunks_exact(stride).any(|raw| {
            let d = unsafe { ptr::read_unaligned(raw.as_ptr().cast::<efi::MemoryDescriptor>()) };
            matches!(d.r#type, efi::ACPI_RECLAIM_MEMORY | efi::ACPI_MEMORY_NVS)
                && d.physical_start <= addr
                && d.number_of_pages
                    .checked_mul(4096)
                    .and_then(|n| d.physical_start.checked_add(n))
                    .is_some_and(|last| last >= end)
        });
        if !allowed {
            return Err(Error::Missing);
        }
        Ok(unsafe { slice::from_raw_parts(addr as *const u8, len) })
    });
    topology.map_err(|_| efi::Status::COMPROMISED_DATA)
}
