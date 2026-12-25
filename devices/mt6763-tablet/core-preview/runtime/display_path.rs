//! Boot-only public survey, before IRQ ownership changes. No MMIO writes.
use ogen_t40_port::scanout::{
    observation::Error,
    path::{Observation, Register, Registers},
};

pub const ENABLED: bool = match option_env!("OGEN_T40_DISPLAY_PATH") {
    Some(v) => v.len() == 1 && v.as_bytes()[0] == b'1',
    None => false,
};
#[used]
static MODE: &[u8] = if ENABLED {
    b"OGEN_NATIVE_DISPLAY_PATH_READ_ONLY_V1"
} else {
    b"OGEN_NATIVE_DISPLAY_PATH_DISABLED_V1"
};
const _: () = assert!(!ENABLED || (super::display_irq::ENABLED && super::usb_diag::ENABLED));
const ACTIVE: bool = ENABLED || super::native_scene::ENABLED;

pub fn validate(tree: &gen_boot::fdt::Fdt<'_>) -> Result<(), &'static str> {
    core::hint::black_box(MODE);
    super::display_update::validate();
    if !ACTIVE {
        return Ok(());
    }
    for (node, address, compatible) in [
        (
            "/smi_larb0@14017000",
            0x14017000,
            &b"mediatek,smi_larb0\0"[..],
        ),
        (
            "/disp_rdma0@1400b000",
            0x1400b000,
            &b"mediatek,disp_rdma0\0"[..],
        ),
        ("/dsi0@14014000", 0x14014000, &b"mediatek,dsi0\0"[..]),
        (
            "/disp_mutex@14016000",
            0x14016000,
            &b"mediatek,disp_mutex\0"[..],
        ),
    ] {
        let reg = tree
            .required(node, "reg")
            .map_err(|_| "Display path register missing")?;
        if reg.len() != 16
            || gen_boot::reg64(reg).ok() != gen_boot::Region::new(address, 4096).ok()
            || tree.required(node, "compatible").ok() != Some(compatible)
        {
            return Err("Exact display path DTB required");
        }
    }
    Ok(())
}
struct Bus;
impl Registers for Bus {
    fn read(&mut self, reg: Register) -> Result<u32, Error> {
        if !ACTIVE {
            return Err(Error::Transport);
        }
        // The closed register constructor and exact validated DTB limit this
        // read to four already-running display blocks. No arbitrary accessor.
        Ok(unsafe { crate::arch::aarch64::mmio::read32(reg.block().address() + reg.offset()) })
    }
}
pub fn capture() -> Option<Observation> {
    if !ACTIVE {
        return None;
    }
    Observation::capture(&mut Bus).ok()
}
pub fn record() -> Option<Observation> {
    if !ENABLED {
        return None;
    }
    let start = super::super::ticks();
    let result = Observation::capture(&mut Bus);
    let end = super::super::ticks();
    match &result {
        Ok(observation) => {
            super::trace::record(0x330, 1, observation.changed());
            for (index, (a, b)) in observation.encoded().enumerate() {
                super::trace::record(0x331 + index as u32, a, b);
            }
        }
        Err(_) => super::trace::record(0x330, 1, 1 << 63),
    }
    super::trace::record(0x33b, start, end);
    result.ok()
}
