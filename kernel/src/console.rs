//! Kernel formatter, independent of the selected console device.
use crate::platform::Console as Device;
use gen_hal::ConsoleDevice;
pub struct Console;
impl Console {
    /// # Safety
    /// Called once on the boot CPU, with the platform's console mapped.
    pub unsafe fn init() {
        unsafe {
            Device::init();
        }
    }
    pub fn get() -> Option<u8> {
        Device::get()
    }
    pub fn put(byte: u8) {
        Device::put(byte);
    }
}
impl core::fmt::Write for Console {
    fn write_str(&mut self, value: &str) -> core::fmt::Result {
        for byte in value.bytes() {
            if byte == b'\n' {
                Device::put(b'\r');
            }
            Device::put(byte);
        }
        Ok(())
    }
}
