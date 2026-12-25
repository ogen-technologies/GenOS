//! Signed native kernel loader. Firmware ownership ends exactly once; there is
//! no disk/variable/PK/KEK/db write and no firmware call after handoff.
#![no_std]
#![no_main]
extern crate alloc;
mod board {
    include!(env!("GEN_OS_PC_LAYOUT"));
}
include!(concat!(env!("OUT_DIR"), "/display.rs"));
const BOOT_LAYOUT: gen_boot::uefi::Layout = board::for_display(DISPLAY_WIDTH, DISPLAY_HEIGHT);
use core::{
    alloc::{GlobalAlloc, Layout},
    ffi::c_void,
    ptr,
    sync::atomic::{AtomicPtr, Ordering},
};
use gen_boot::uefi::{self, Handoff};
use r_efi::efi;
mod graphics;
static SERVICES: AtomicPtr<efi::BootServices> = AtomicPtr::new(ptr::null_mut());
struct Allocator;
#[global_allocator]
static ALLOCATOR: Allocator = Allocator;
unsafe impl GlobalAlloc for Allocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let bs = SERVICES.load(Ordering::Acquire);
        if bs.is_null() {
            return ptr::null_mut();
        }
        let Some(bytes) = layout
            .size()
            .checked_add(layout.align())
            .and_then(|v| v.checked_add(core::mem::size_of::<usize>()))
        else {
            return ptr::null_mut();
        };
        let mut raw = ptr::null_mut();
        if unsafe { ((*bs).allocate_pool)(efi::LOADER_DATA, bytes, &mut raw) }.is_error() {
            return ptr::null_mut();
        }
        let aligned = ((raw as usize + core::mem::size_of::<usize>() + layout.align() - 1)
            & !(layout.align() - 1)) as *mut u8;
        unsafe { (aligned as *mut usize).sub(1).write(raw as usize) };
        aligned
    }
    unsafe fn dealloc(&self, p: *mut u8, _: Layout) {
        let bs = SERVICES.load(Ordering::Acquire);
        if !bs.is_null() {
            unsafe {
                let raw = (p as *mut usize).sub(1).read();
                ((*bs).free_pool)(raw as *mut c_void);
            }
        }
    }
}
static KERNEL: &[u8] = include_bytes!(env!("GEN_OS_KERNEL_ELF"));
static PUBLIC: &[u8] = include_bytes!(env!("GEN_OS_KERNEL_PUBLIC"));
static SIGNATURE: &[u8] = include_bytes!(env!("GEN_OS_KERNEL_SIGNATURE"));
#[repr(C, align(8))]
struct Map([u8; 128 * 1024]);
static mut MAP: Map = Map([0; 128 * 1024]);
fn word(bytes: &[u8], offset: usize, n: usize) -> Result<u64, efi::Status> {
    let b = bytes
        .get(offset..offset.checked_add(n).ok_or(efi::Status::LOAD_ERROR)?)
        .ok_or(efi::Status::LOAD_ERROR)?;
    let mut v = 0;
    for (i, &c) in b.iter().enumerate() {
        v |= u64::from(c) << (i * 8)
    }
    Ok(v)
}
unsafe fn print(st: *mut efi::SystemTable, text: &str) {
    let mut b = [0u16; 128];
    for c in text.as_bytes().chunks(126) {
        for (i, &v) in c.iter().enumerate() {
            b[i] = u16::from(v)
        }
        b[c.len()] = 0;
        unsafe {
            ((*(*st).con_out).output_string)((*st).con_out, b.as_mut_ptr());
        }
    }
}
unsafe fn secure_variables(st: *mut efi::SystemTable) -> Result<(u8, u8), efi::Status> {
    let mut values = [0; 2];
    for (index, name) in [b"SecureBoot".as_slice(), b"SetupMode".as_slice()]
        .iter()
        .enumerate()
    {
        let mut key = [0u16; 16];
        for (i, c) in name.iter().enumerate() {
            key[i] = u16::from(*c)
        }
        let mut guid = efi::Guid::from_fields(
            0x8be4df61,
            0x93ca,
            0x11d2,
            0xaa,
            0x0d,
            &[0x00, 0xe0, 0x98, 0x03, 0x2b, 0x8c],
        );
        let mut bytes = 1;
        let mut value = 0u8;
        let s = unsafe {
            ((*(*st).runtime_services).get_variable)(
                key.as_mut_ptr(),
                &mut guid,
                ptr::null_mut(),
                &mut bytes,
                (&mut value as *mut u8).cast(),
            )
        };
        unsafe {
            print(
                st,
                &alloc::format!(
                    "OGEN UEFI public boot flag {}: status={:x} bytes={} value={}\r\n",
                    index,
                    s.as_usize(),
                    bytes,
                    value
                ),
            );
        }
        if s.is_error() || bytes != 1 || value > 1 {
            return Err(efi::Status::SECURITY_VIOLATION);
        }
        values[index] = value;
    }
    if values[0] + values[1] > 1 {
        return Err(efi::Status::SECURITY_VIOLATION);
    }
    Ok((values[0], values[1]))
}
unsafe fn load() -> Result<u64, efi::Status> {
    if KERNEL.len() < 64
        || KERNEL.len() > 64 * 1024 * 1024
        || KERNEL[..7] != *b"\x7fELF\x02\x01\x01"
        || word(KERNEL, 16, 2)? != 2
        || word(KERNEL, 18, 2)? != 62
    {
        return Err(efi::Status::LOAD_ERROR);
    }
    let hash = gen_crypto::digest(KERNEL);
    let message = uefi::transcript(KERNEL.len() as u64, hash);
    if PUBLIC.len() != 1952
        || SIGNATURE.len() != 3309
        || !gen_crypto::Vault::verify(PUBLIC, &message, uefi::SIGNING_CONTEXT, SIGNATURE)
            .map_err(|_| efi::Status::SECURITY_VIOLATION)?
    {
        return Err(efi::Status::SECURITY_VIOLATION);
    }
    let entry = word(KERNEL, 24, 8)?;
    let at = usize::try_from(word(KERNEL, 32, 8)?).map_err(|_| efi::Status::LOAD_ERROR)?;
    let count = word(KERNEL, 56, 2)? as usize;
    if word(KERNEL, 54, 2)? != 56 || count == 0 || count > 16 {
        return Err(efi::Status::LOAD_ERROR);
    }
    let mut ranges = [(0u64, 0u64); 16];
    let mut used = 0;
    let mut executable = false;
    for n in 0..count {
        let p = at.checked_add(n * 56).ok_or(efi::Status::LOAD_ERROR)?;
        if word(KERNEL, p, 4)? != 1 {
            continue;
        }
        let flags = word(KERNEL, p + 4, 4)?;
        let offset = word(KERNEL, p + 8, 8)?;
        let va = word(KERNEL, p + 16, 8)?;
        let pa = word(KERNEL, p + 24, 8)?;
        let file = word(KERNEL, p + 32, 8)?;
        let mem = word(KERNEL, p + 40, 8)?;
        let end = pa.checked_add(mem).ok_or(efi::Status::LOAD_ERROR)?;
        if ![4, 5, 6].contains(&flags)
            || va != pa
            || pa < BOOT_LAYOUT.owned_start
            || end >= BOOT_LAYOUT.handoff
            || mem == 0
            || file > mem
            || offset
                .checked_add(file)
                .is_none_or(|v| v > KERNEL.len() as u64)
            || pa % 4096 != 0
            || ranges[..used].iter().any(|&(a, b)| pa < b && a < end)
        {
            return Err(efi::Status::LOAD_ERROR);
        }
        ranges[used] = (pa, end);
        used += 1;
        executable |= flags == 5 && entry >= pa && entry < pa + file;
        unsafe {
            ptr::copy_nonoverlapping(
                KERNEL.as_ptr().add(offset as usize),
                pa as *mut u8,
                file as usize,
            );
            ptr::write_bytes((pa + file) as *mut u8, 0, (mem - file) as usize);
        }
    }
    if !executable {
        return Err(efi::Status::LOAD_ERROR);
    }
    Ok(entry)
}
/// Starts the loader through the firmware-owned UEFI image entry point.
///
/// # Safety
/// The firmware must supply its live image handle and a valid system table whose
/// referenced tables and services remain accessible until ExitBootServices.
/// This entry point must run once on the bootstrap processor before any other
/// owner accesses the memory reserved by the board layout.
#[unsafe(no_mangle)]
pub unsafe extern "efiapi" fn efi_main(
    handle: efi::Handle,
    st: *mut efi::SystemTable,
) -> efi::Status {
    if st.is_null() || unsafe { (*st).hdr.signature } != efi::SYSTEM_TABLE_SIGNATURE {
        return efi::Status::INVALID_PARAMETER;
    }
    let bs = unsafe { (*st).boot_services };
    if bs.is_null() {
        return efi::Status::INVALID_PARAMETER;
    }
    SERVICES.store(bs, Ordering::Release);
    unsafe { print(st, "OGEN UEFI / signed x86-64 kernel\r\n") };
    let result: Result<(), efi::Status> = (|| unsafe {
        BOOT_LAYOUT
            .validate()
            .map_err(|_| efi::Status::INVALID_PARAMETER)?;
        let (secure, setup) = secure_variables(st)?;
        print(st, "OGEN UEFI variables accepted\r\n");
        let framebuffer =
            graphics::select(bs, (*st).console_out_handle, DISPLAY_WIDTH, DISPLAY_HEIGHT)?;
        print(st, "OGEN UEFI GOP accepted\r\n");
        let mut address = BOOT_LAYOUT.owned_start;
        let pages = ((BOOT_LAYOUT.owned_end - BOOT_LAYOUT.owned_start) / 4096) as usize;
        let s =
            ((*bs).allocate_pages)(efi::ALLOCATE_ADDRESS, efi::LOADER_DATA, pages, &mut address);
        if s.is_error() {
            print(
                st,
                &alloc::format!("OGEN UEFI reserve status={:x}\r\n", s.as_usize()),
            );
            let mut bytes = 128 * 1024;
            let mut key = 0;
            let mut stride = 0;
            let mut version = 0;
            let map = (&raw mut MAP).cast::<efi::MemoryDescriptor>();
            if !((*bs).get_memory_map)(&mut bytes, map, &mut key, &mut stride, &mut version)
                .is_error()
                && stride >= core::mem::size_of::<efi::MemoryDescriptor>()
            {
                for i in 0..bytes / stride {
                    let m = (map
                        .cast::<u8>()
                        .add(i * stride)
                        .cast::<efi::MemoryDescriptor>())
                    .read_unaligned();
                    if m.physical_start < BOOT_LAYOUT.owned_end
                        && m.physical_start + m.number_of_pages * 4096 > BOOT_LAYOUT.owned_start
                        && m.r#type != efi::CONVENTIONAL_MEMORY
                    {
                        print(
                            st,
                            &alloc::format!(
                                "UEFI occupied type={} base={:x} pages={:x}\r\n",
                                m.r#type,
                                m.physical_start,
                                m.number_of_pages
                            ),
                        );
                    }
                }
            }
        }
        if s.is_error() || address != BOOT_LAYOUT.owned_start {
            return Err(efi::Status::OUT_OF_RESOURCES);
        }
        core::ptr::write_bytes(
            BOOT_LAYOUT.owned_start as *mut u8,
            0,
            (BOOT_LAYOUT.owned_end - BOOT_LAYOUT.owned_start) as usize,
        );
        print(st, "OGEN UEFI RAM reserved\r\n");
        let entry = load()?;
        print(st, "OGEN UEFI kernel authenticated\r\n");
        let handoff = BOOT_LAYOUT.handoff as *mut Handoff;
        handoff.write(Handoff::empty(BOOT_LAYOUT));
        (*handoff).framebuffer = framebuffer;
        (*handoff).secure_boot = secure;
        (*handoff).setup_mode = setup;
        (*handoff).kernel_hash = gen_crypto::digest(KERNEL);
        if INFERENCE {
            let reservations = board::inference();
            reservations
                .validate(&*handoff, false)
                .map_err(|_| efi::Status::INVALID_PARAMETER)?;
            for region in reservations
                .regions()
                .map_err(|_| efi::Status::INVALID_PARAMETER)?
            {
                let mut start = region.start;
                let status = ((*bs).allocate_pages)(
                    efi::ALLOCATE_ADDRESS,
                    efi::LOADER_DATA,
                    (region.size / 4096) as usize,
                    &mut start,
                );
                if status.is_error() || start != region.start {
                    return Err(efi::Status::OUT_OF_RESOURCES);
                }
            }
            let extension = board::INFERENCE_EXTENSION as *mut uefi::inference::Extension;
            extension.write(uefi::inference::Extension::new(
                reservations,
                (*handoff).kernel_hash,
            ));
            print(st, "OGEN UEFI inference high reservations accepted\r\n");
        }
        if (*st).number_of_table_entries > 256 {
            return Err(efi::Status::UNSUPPORTED);
        }
        for i in 0..(*st).number_of_table_entries {
            let table = &*(*st).configuration_table.add(i);
            if table.vendor_guid == efi::ACPI_20_TABLE_GUID {
                (*handoff).rsdp = table.vendor_table as u64;
            }
        }
        let mut time: efi::Time = core::mem::zeroed();
        if !((*(*st).runtime_services).get_time)(&mut time, ptr::null_mut()).is_error()
            && (2000..=2100).contains(&time.year)
            && (1..=12).contains(&time.month)
            && (1..=31).contains(&time.day)
            && time.hour < 24
            && time.minute < 60
            && time.second < 60
        {
            // This q35 recipe fixes RTC base=UTC; physical boards require their own
            // qualified clock policy before using an unspecified UEFI timezone.
            let leap =
                |y: u16| y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
            let mut days = 0u64;
            for y in 1970..time.year {
                days += if leap(y) { 366 } else { 365 }
            }
            let months = [31u8, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
            for m in 1..time.month {
                days +=
                    u64::from(months[usize::from(m - 1)]) + u64::from(m == 2 && leap(time.year));
            }
            (*handoff).utc_seconds = (days + u64::from(time.day - 1)) * 86400
                + u64::from(time.hour) * 3600
                + u64::from(time.minute) * 60
                + u64::from(time.second);
        }
        print(st, "OGEN UEFI signature verified / ownership reserved\r\n");
        let mut key = 0;
        let mut stride = 0;
        let mut version = 0;
        let mut accepted = false;
        for _ in 0..3 {
            let mut bytes = 128 * 1024;
            let p = (&raw mut MAP).cast::<efi::MemoryDescriptor>();
            let s = ((*bs).get_memory_map)(&mut bytes, p, &mut key, &mut stride, &mut version);
            if s.is_error()
                || stride < core::mem::size_of::<efi::MemoryDescriptor>()
                || bytes % stride != 0
                || bytes / stride > uefi::MEMORY_CAPACITY
            {
                return Err(efi::Status::BUFFER_TOO_SMALL);
            }
            (*handoff).memory_count = (bytes / stride) as u32;
            (*handoff).descriptor_version = version;
            for i in 0..bytes / stride {
                let m = (p
                    .cast::<u8>()
                    .add(i * stride)
                    .cast::<efi::MemoryDescriptor>())
                .read_unaligned();
                (*handoff).memory[i] = uefi::Memory {
                    kind: m.r#type,
                    reserved: 0,
                    start: m.physical_start,
                    pages: m.number_of_pages,
                    attributes: m.attribute,
                };
            }
            if (*handoff).validate_for(BOOT_LAYOUT).is_err() {
                return Err(efi::Status::SECURITY_VIOLATION);
            }
            let s = ((*bs).exit_boot_services)(handle, key);
            if !s.is_error() {
                accepted = true;
                break;
            }
            if s != efi::Status::INVALID_PARAMETER {
                return Err(s);
            }
        }
        if !accepted {
            return Err(efi::Status::ABORTED);
        }
        SERVICES.store(ptr::null_mut(), Ordering::Release);
        core::arch::asm!("cli", options(nostack));
        let entry: extern "sysv64" fn(usize) -> ! = core::mem::transmute(entry as usize);
        entry(handoff as usize)
    })();
    match result {
        Err(status) => {
            unsafe { print(st, "OGEN UEFI refused handoff\r\n") };
            status
        }
        Ok(()) => efi::Status::ABORTED,
    }
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {
        unsafe {
            core::arch::asm!("cli", "hlt", options(nostack));
        }
    }
}
#[unsafe(no_mangle)]
unsafe extern "Rust" fn __getrandom_v03_custom(
    _: *mut u8,
    _: usize,
) -> Result<(), getrandom_error::Error> {
    Err(getrandom_error::Error::UNSUPPORTED)
}
