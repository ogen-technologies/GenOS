//! Public, read-only display survey, only in the isolated USB raster image.
use ogen_t40_port::scanout::observation::{self, Observation, Register, Registers};

#[used]
static MODE: &[u8] = if super::gpu_shader::RASTER || super::display_irq::ENABLED {
    b"OGEN_NATIVE_SCANOUT_OBSERVATION_V1"
} else {
    b"OGEN_NATIVE_SCANOUT_OBSERVATION_DISABLED_V1"
};
struct Bus;
impl Registers for Bus {
    fn read(&mut self, register: Register) -> Result<u32, observation::Error> {
        if !super::native_scene::ENABLED
            && (!(super::gpu_shader::RASTER || super::display_irq::ENABLED)
                || !super::usb_diag::ENABLED)
        {
            return Err(observation::Error::Transport);
        }
        // BSP handoff validation already requires this exact OVL0 DTB region.
        // Register can only be constructed by the bounded read-only survey.
        Ok(unsafe {
            crate::arch::aarch64::mmio::read32(0x14008000 + usize::from(register.offset()))
        })
    }
}
pub fn capture() -> Option<Observation> {
    Observation::capture(&mut Bus).ok()
}
pub fn record() -> Option<Observation> {
    core::hint::black_box(MODE);
    if !(super::gpu_shader::RASTER || super::display_irq::ENABLED) || !super::usb_diag::ENABLED {
        return None;
    }
    let start = super::super::ticks();
    let result = Observation::capture(&mut Bus);
    let end = super::super::ticks();
    match &result {
        Ok(observation) => {
            super::trace::record(0x310, 1, u64::from(observation.repeat_equal()) << 32);
            for (index, (a, b)) in observation.encoded().enumerate() {
                super::trace::record(0x311 + index as u32, a, b);
            }
        }
        Err(_) => super::trace::record(0x310, 1, 1),
    }
    super::trace::record(0x318, start, end);
    result.ok()
}
