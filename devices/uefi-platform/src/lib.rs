//! Bounded protocol lookup. Firmware retains every interface and handle.
#![no_std]
use core::{mem::size_of, ptr};
use r_efi::efi;

/// # Safety
/// Caller owns a live UEFI boot-services context before ExitBootServices.
pub unsafe fn handles<'a>(
    bs: &efi::BootServices,
    mut guid: efi::Guid,
    out: &'a mut [efi::Handle],
) -> Result<&'a [efi::Handle], efi::Status> {
    let mut bytes = size_of_val(out);
    let status = (bs.locate_handle)(
        efi::BY_PROTOCOL,
        &mut guid,
        ptr::null_mut(),
        &mut bytes,
        out.as_mut_ptr(),
    );
    if status == efi::Status::NOT_FOUND {
        return Ok(&[]);
    }
    if status.is_error() {
        return Err(status);
    }
    if bytes > size_of_val(out) || !bytes.is_multiple_of(size_of::<efi::Handle>()) {
        return Err(efi::Status::DEVICE_ERROR);
    }
    Ok(&out[..bytes / size_of::<efi::Handle>()])
}

/// # Safety
/// Handle and boot services must be live. T must match the specified protocol.
pub unsafe fn interface<T>(
    bs: &efi::BootServices,
    handle: efi::Handle,
    mut guid: efi::Guid,
) -> Option<*mut T> {
    if handle.is_null() {
        return None;
    }
    let mut raw = ptr::null_mut();
    let status = (bs.handle_protocol)(handle, &mut guid, &mut raw);
    (!status.is_error() && !raw.is_null()).then_some(raw.cast())
}
