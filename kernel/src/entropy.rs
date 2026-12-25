use crate::platform;
use core::sync::atomic::{AtomicBool, Ordering};
use gen_hal::Platform;
use gen_hal::services::EntropySource;
static BUSY: AtomicBool = AtomicBool::new(false);
static mut SOURCE: Option<platform::Entropy> = None;
/// # Safety
/// Once on CPU0 after MMIO, DMA and the clock are ready.
pub unsafe fn init() -> Result<(), gen_hal::services::DeviceError> {
    unsafe {
        SOURCE = Some(platform::Active::init_entropy()?);
    }
    Ok(())
}
#[unsafe(no_mangle)]
unsafe extern "Rust" fn __getrandom_v03_custom(
    pointer: *mut u8,
    length: usize,
) -> Result<(), getrandom::Error> {
    let unavailable = getrandom::Error::UNSUPPORTED;
    if BUSY.swap(true, Ordering::Acquire) {
        return Err(unavailable);
    }
    // SAFETY: getrandom provides a valid uniquely borrowed destination. SOURCE
    // is exclusive under BUSY; interrupt handlers never enter this service.
    let result = unsafe {
        let output = core::slice::from_raw_parts_mut(pointer, length);
        let source = &raw mut SOURCE;
        match (&mut *source).as_mut() {
            Some(source) => source.fill(output).map_err(|_| unavailable),
            None => Err(unavailable),
        }
    };
    BUSY.store(false, Ordering::Release);
    result
}
