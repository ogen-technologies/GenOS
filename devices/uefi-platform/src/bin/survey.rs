//! Firmware-side read-only inventory. Do not start a controller, change a
//! graphics mode, open a volume or exit boot services. Return to the caller.
#![no_std]
#![no_main]
use core::{
    fmt::{self, Write},
    ptr,
};
use ogen_uefi_platform::{handles, interface};
use r_efi::{
    efi,
    protocols::{graphics_output as gop, pci_io as pci, simple_text_output},
};

struct Console(*mut simple_text_output::Protocol);
impl Write for Console {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for part in s.as_bytes().chunks(94) {
            let mut line = [0u16; 96];
            for (dst, &src) in line.iter_mut().zip(part) {
                *dst = u16::from(src);
            }
            if unsafe { ((*self.0).output_string)(self.0, line.as_mut_ptr()) }.is_error() {
                return Err(fmt::Error);
            }
        }
        Ok(())
    }
}

unsafe fn run(st: &efi::SystemTable) -> Result<(), efi::Status> {
    let bs = unsafe { st.boot_services.as_ref() }.ok_or(efi::Status::NOT_READY)?;
    if st.con_out.is_null() {
        return Err(efi::Status::NOT_READY);
    }
    let mut out = Console(st.con_out);
    macro_rules! report { ($($arg:tt)*) => { write!(out,$($arg)*).map_err(|_|efi::Status::DEVICE_ERROR)? }; }
    report!("OGEN PC SURVEY 1\r\n");
    #[cfg(target_arch = "x86_64")]
    {
        // CPUID leaf 1 contains family/model/stepping, no CPU serial.
        let info = unsafe { core::arch::x86_64::__cpuid(1) };
        report!("CPU x86_64 signature={:08x}\r\n", info.eax);
    }
    let mut list = [ptr::null_mut(); 256];
    let mut functions = 0;
    for &handle in unsafe { handles(bs, pci::PROTOCOL_GUID, &mut list)? } {
        let p = unsafe { interface::<pci::Protocol>(bs, handle, pci::PROTOCOL_GUID) }
            .ok_or(efi::Status::DEVICE_ERROR)?;
        let (mut segment, mut bus, mut slot, mut function) = (0, 0, 0, 0);
        let mut header = [0u32; 3];
        let location =
            unsafe { ((*p).get_location)(p, &mut segment, &mut bus, &mut slot, &mut function) };
        let status =
            unsafe { ((*p).pci.read)(p, pci::WIDTH_UINT32, 0, 3, header.as_mut_ptr().cast()) };
        if location.is_error()
            || status.is_error()
            || segment > 65535
            || bus > 255
            || slot > 31
            || function > 7
            || header[0] as u16 == 0xffff
        {
            return Err(efi::Status::DEVICE_ERROR);
        }
        report!(
            "PCI {:04x}:{:02x}:{:02x}.{} {:04x}:{:04x} class={:06x} rev={:02x}\r\n",
            segment,
            bus,
            slot,
            function,
            header[0] as u16,
            header[0] >> 16,
            header[2] >> 8,
            header[2] as u8
        );
        functions += 1;
    }
    let mut scanouts = 0;
    for &handle in unsafe { handles(bs, gop::PROTOCOL_GUID, &mut list)? } {
        let p = unsafe { interface::<gop::Protocol>(bs, handle, gop::PROTOCOL_GUID) }
            .ok_or(efi::Status::DEVICE_ERROR)?;
        let Some(m) = (unsafe { (*p).mode.as_ref() }) else {
            continue;
        };
        if m.mode >= m.max_mode || m.size_of_info < size_of::<gop::ModeInformation>() {
            continue;
        }
        let Some(i) = (unsafe { m.info.as_ref() }) else {
            continue;
        };
        let fb = gen_boot::uefi::Framebuffer {
            start: m.frame_buffer_base,
            bytes: m.frame_buffer_size as u64,
            width: i.horizontal_resolution,
            height: i.vertical_resolution,
            stride: i.pixels_per_scan_line,
            format: i.pixel_format,
        };
        let direct = fb.validate().is_ok();
        report!(
            "GOP {}x{} stride={} format={} direct={}\r\n",
            fb.width,
            fb.height,
            fb.stride,
            fb.format,
            u8::from(direct)
        );
        scanouts += usize::from(direct);
    }
    let topology = unsafe { acpi::survey(st, bs)? };
    report!(
        "ACPI cpu_enabled={} io_apics={} ecam_windows={} remapping_units={}\r\n",
        topology.cpus,
        topology.io_apics,
        topology.ecam,
        topology.iommu
    );
    report!(
        "OGEN PC SURVEY END pci={} direct_gop={}\r\n",
        functions,
        scanouts
    );
    Ok(())
}

#[path = "../acpi.rs"]
mod acpi;
#[unsafe(no_mangle)]
unsafe extern "efiapi" fn efi_main(_: efi::Handle, st: *mut efi::SystemTable) -> efi::Status {
    let Some(st) = (unsafe { st.as_ref() }) else {
        return efi::Status::INVALID_PARAMETER;
    };
    match unsafe { run(st) } {
        Ok(()) => efi::Status::SUCCESS,
        Err(status) => {
            if !st.con_out.is_null() {
                let _ = write!(
                    Console(st.con_out),
                    "OGEN PC SURVEY INCOMPLETE status={:x}\r\n",
                    status.as_usize()
                );
            }
            status
        }
    }
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {
        core::hint::spin_loop();
    }
}
