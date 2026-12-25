//! Select one direct scanout before ExitBootServices. On hybrid systems ConOut
//! and the first enumerated GOP need not denote the same display controller.
use core::{mem::size_of, ptr};
use gen_boot::uefi::Framebuffer;
use ogen_uefi_platform::{handles, interface};
use r_efi::{efi, protocols::graphics_output as gop};

fn matches(info: &gop::ModeInformation, width: u32, height: u32) -> bool {
    info.horizontal_resolution == width
        && info.vertical_resolution == height
        && info.pixel_format <= gop::PIXEL_BLUE_GREEN_RED_RESERVED_8_BIT_PER_COLOR
        && (width..=16384).contains(&info.pixels_per_scan_line)
}

unsafe fn current(p: *mut gop::Protocol, width: u32, height: u32) -> Option<Framebuffer> {
    let mode = unsafe { (*p).mode.as_ref()? };
    if mode.mode >= mode.max_mode || mode.size_of_info < size_of::<gop::ModeInformation>() {
        return None;
    }
    let info = unsafe { mode.info.as_ref()? };
    if !matches(info, width, height) {
        return None;
    }
    let fb = Framebuffer {
        start: mode.frame_buffer_base,
        bytes: mode.frame_buffer_size as u64,
        width,
        height,
        stride: info.pixels_per_scan_line,
        format: info.pixel_format,
    };
    fb.validate().ok().map(|()| fb)
}

unsafe fn configure(
    bs: *mut efi::BootServices,
    p: *mut gop::Protocol,
    width: u32,
    height: u32,
) -> Option<Framebuffer> {
    let count = unsafe { (*p).mode.as_ref()? }.max_mode;
    if !(1..=256).contains(&count) {
        return None;
    }
    for index in 0..count {
        let mut bytes = 0;
        let mut info = ptr::null_mut();
        let status = unsafe { ((*p).query_mode)(p, index, &mut bytes, &mut info) };
        if status.is_error() || info.is_null() {
            continue;
        }
        let suitable =
            bytes >= size_of::<gop::ModeInformation>() && matches(unsafe { &*info }, width, height);
        unsafe {
            ((*bs).free_pool)(info.cast());
        }
        if suitable
            && !unsafe { ((*p).set_mode)(p, index) }.is_error()
            && let Some(fb) = unsafe { current(p, width, height) }
        {
            return Some(fb);
        }
    }
    None
}

/// Prefer the firmware console. Across other controllers keep an already
/// usable scanout before asking the firmware to reprogram a mode.
pub(super) unsafe fn select(
    bs: *mut efi::BootServices,
    console: efi::Handle,
    width: u32,
    height: u32,
) -> Result<Framebuffer, efi::Status> {
    let preferred = unsafe { interface::<gop::Protocol>(&*bs, console, gop::PROTOCOL_GUID) };
    if let Some(p) = preferred
        && let Some(fb) =
            unsafe { current(p, width, height).or_else(|| configure(bs, p, width, height)) }
    {
        return Ok(fb);
    }
    let mut buffer = [ptr::null_mut(); 32];
    let outputs = unsafe { handles(&*bs, gop::PROTOCOL_GUID, &mut buffer)? };
    let mut controllers = [ptr::null_mut(); 32];
    let mut count = 0;
    for &handle in outputs {
        let Some(p) = (unsafe { interface::<gop::Protocol>(&*bs, handle, gop::PROTOCOL_GUID) })
        else {
            continue;
        };
        if Some(p) == preferred || controllers[..count].contains(&p) {
            continue;
        }
        if let Some(fb) = unsafe { current(p, width, height) } {
            return Ok(fb);
        }
        controllers[count] = p;
        count += 1;
    }
    controllers[..count]
        .iter()
        .find_map(|&p| unsafe { configure(bs, p, width, height) })
        .ok_or(efi::Status::UNSUPPORTED)
}
