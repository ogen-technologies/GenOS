//! Isolated, read-only charger-bus qualification before application services.
//! Never a native charging/protection grant. No charge setting can be written.
use ogen_t40_port::{
    charger_observation::{Observation, Register as Chip},
    i2c::{self, Charger, Registers},
};

use super::charger_bus::{Access, Bus};
fn read32(address: usize) -> u32 {
    unsafe { crate::arch::aarch64::mmio::read32(address) }
}
pub const ENABLED: bool = super::usb_diag::CHARGER;
#[used]
static MODE: &[u8] = if ENABLED {
    b"OGEN_NATIVE_CHARGER_READ_V1"
} else {
    b"OGEN_NATIVE_CHARGER_READ_DISABLED_V1"
};
const CLOCK: usize = 0x10001000;
const MASK: u32 = 0x600000;
pub fn validate(tree: &gen_boot::fdt::Fdt<'_>) -> Result<(), &'static str> {
    core::hint::black_box(MODE);
    if !ENABLED && !super::system_charge::ENABLED {
        return Ok(());
    }
    for (node, key, value) in [
        ("/i2c@11014000", "compatible", &b"mediatek,mt6763-i2c\0"[..]),
        (
            "/i2c@11014000",
            "reg",
            &[
                0, 0, 0, 0, 0x11, 1, 0x40, 0, 0, 0, 0, 0, 0, 0, 0x10, 0, 0, 0, 0, 0, 0x11, 0, 3,
                0x80, 0, 0, 0, 0, 0, 0, 0, 0x80,
            ][..],
        ),
        (
            "/i2c@11014000",
            "clocks",
            &[
                0, 0, 0, 5, 0, 0, 0, 73, 0, 0, 0, 5, 0, 0, 0, 43, 0, 0, 0, 5, 0, 0, 0, 72,
            ][..],
        ),
        ("/i2c@11014000", "clock-names", &b"main\0dma\0arb\0"[..]),
        ("/i2c@11014000", "clock-div", &[0, 0, 0, 5][..]),
        (
            "/infracfg_ao@10001000",
            "compatible",
            &b"mediatek,infracfg_ao\0syscon\0"[..],
        ),
        (
            "/infracfg_ao@10001000",
            "reg",
            &[0, 0, 0, 0, 0x10, 0, 0x10, 0, 0, 0, 0, 0, 0, 0, 0x10, 0][..],
        ),
        ("/infracfg_ao@10001000", "phandle", &[0, 0, 0, 5][..]),
        (
            "/i2c@11014000/eta696x@6b",
            "compatible",
            &b"mediatek,eta696x\0"[..],
        ),
        ("/i2c@11014000/eta696x@6b", "reg", &[0, 0, 0, 0x6b][..]),
    ] {
        if tree
            .required(node, key)
            .map_err(|_| "charger DTB resource")?
            != value
        {
            return Err("charger DTB resource differs");
        }
    }
    Ok(())
}
fn sample(driver: &mut Charger, bus: &mut Bus, reg: Chip) -> Result<u8, i2c::Error> {
    super::trace::record(0x39b, 3, reg as u64);
    let result = (|| {
        driver.start(bus, reg, super::super::ticks())?;
        loop {
            let now = super::super::ticks();
            if let Some(value) = driver.poll(bus, now)? {
                super::trace::record(0x39c, reg as u64, u64::from(value));
                return Ok(value);
            }
            super::feed();
            // Cold diagnostic only. The finite loop also lets the driver's
            // poll limit terminate if the architectural counter freezes.
            for _ in 0..4096 {
                if super::super::ticks().wrapping_sub(now) >= 650 {
                    break;
                }
                core::hint::spin_loop();
            }
        }
    })();
    if result.is_err() {
        super::trace::record(
            0x39e,
            u64::from(bus.read(i2c::STATUS).unwrap_or(u16::MAX)),
            u64::from(bus.read(i2c::START).unwrap_or(u16::MAX)),
        );
    }
    result
}
pub fn run() {
    if !ENABLED {
        return;
    }
    let started = super::super::ticks();
    let pin = read32(0x100053a0);
    let before = read32(CLOCK + 0xac);
    super::trace::record(0x390, 2, 9);
    super::trace::record(0x391, u64::from(pin), u64::from(before));
    let mut flags = 0u64;
    let mut error = 0u64;
    let mut bytes = 0u64;
    if pin >> 4 & 7 != 1 || pin >> 16 & 7 != 1 || before == u32::MAX {
        error = 1;
    } else if before & MASK != 0 {
        // First qualification adopts an already-running bus. Never enable a
        // clock for an uninspected controller or resume an inherited DMA job.
        error = 2;
    } else {
        super::trace::record(0x392, u64::from(MASK), u64::from(before));
        {
            let attempt = (|| {
                super::trace::record(0x39b, 1, 0);
                let mut bus = Bus::capture()?;
                let result = (|| {
                    super::trace::record(0x39b, 2, 0);
                    let mut driver = Charger::init(&mut bus)?;
                    bus.mode = Access::Read;
                    let cv = sample(&mut driver, &mut bus, Chip::Regulation)?;
                    let mut observation = Observation::new();
                    let mut snapshot = None;
                    while let Some(reg) = observation.next() {
                        let value = sample(&mut driver, &mut bus, reg)?;
                        snapshot = observation.accept(Ok(value));
                    }
                    let status = snapshot
                        .ok_or(i2c::Error::Invalid)?
                        .map_err(|_| i2c::Error::Invalid)?;
                    if sample(&mut driver, &mut bus, Chip::Regulation)? != cv {
                        return Err(i2c::Error::Invalid);
                    }
                    bytes = u64::from(status.identity_raw)
                        | u64::from(status.input_raw) << 8
                        | u64::from(status.control_raw) << 16
                        | u64::from(cv) << 24
                        | u64::from(status.timer_raw) << 32
                        | u64::from(status.status_raw) << 40;
                    flags |= 1;
                    Ok(())
                })();
                // A failed read never permits claiming a restored controller.
                if bus.restore().is_ok() {
                    flags |= 2;
                }
                super::trace::record(0x39d, 1, u64::from(flags & 2 != 0));
                result
            })();
            if let Err(e) = attempt {
                error = 0x100 + e as u64;
            }
        }
        // Preserve all clock bits: no CCF/GPIO write exists in this scope.
        if read32(CLOCK + 0xac) == before {
            flags |= 4;
        }
    }
    super::trace::record(0x393, bytes, flags);
    super::trace::record(0x394, error, super::super::ticks().wrapping_sub(started));
    // No native charge/protection/admission is inferred from register reads.
    super::trace::record(0x395, 0, 0);
    if error == 0 && flags == 7 {
        super::trace::record(0x39b, 5, 0);
    }
}
