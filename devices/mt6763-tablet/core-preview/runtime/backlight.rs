//! UI-owner PWM access after black/public framebuffer presentation.
use ogen_t40_port::backlight::{self, Backlight, Error, Registers};
#[used]
static MODE: &[u8] = if super::runtime_trial::ENABLED
    || cfg!(all(
        feature = "development-installation",
        not(feature = "device-enrollment")
    )) {
    b"OGEN_NATIVE_BACKLIGHT_ENABLED_V1"
} else {
    b"OGEN_NATIVE_BACKLIGHT_DISABLED_V1"
};
pub struct Bus;
impl Registers for Bus {
    fn read(&mut self, offset: u16) -> Result<u32, Error> {
        if !matches!(
            offset,
            backlight::ENABLE | backlight::CONTROL | backlight::COMMIT
        ) {
            return Err(Error::Transport);
        }
        Ok(unsafe { crate::arch::aarch64::mmio::read32(0x1100e000 + usize::from(offset)) })
    }
    fn write(&mut self, offset: u16, value: u32) -> Result<(), Error> {
        if !(matches!(offset, backlight::ENABLE | backlight::CONTROL)
            || (offset == backlight::COMMIT && value <= 1))
        {
            return Err(Error::Transport);
        }
        unsafe {
            crate::arch::aarch64::mmio::write32(0x1100e000 + usize::from(offset), value);
        }
        crate::arch::aarch64::mmio::barrier();
        Ok(())
    }
}
pub fn capture() -> Option<Backlight> {
    core::hint::black_box(MODE);
    if !super::native_scene::ENABLED
        && !super::charge_trial::ENABLED
        && !cfg!(all(
            feature = "development-installation",
            not(feature = "device-enrollment")
        ))
    {
        return None;
    }
    match Backlight::capture(&mut Bus) {
        Ok(b) => Some(b),
        Err(e) => {
            super::trace::record(0x1c2, 0, e as u64 + 1);
            None
        }
    }
}
