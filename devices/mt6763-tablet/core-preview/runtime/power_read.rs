//! Isolated native metrology before GIC/UI/services. No charge-setting write.
use super::power_bus::{Bus, Role};
use ogen_t40_port::pwrap::{
    Error,
    analog::{Adc, Channel, Sample as Analog},
    gauge::{Current, Sample as Gauge},
};
pub const ENABLED: bool = super::usb_diag::POWER_READ;
#[used]
static MODE: &[u8] = if ENABLED {
    b"OGEN_NATIVE_POWER_SENSORS_READ_V1"
} else {
    b"OGEN_NATIVE_POWER_SENSORS_READ_DISABLED_V1"
};
pub fn validate(tree: &gen_boot::fdt::Fdt<'_>) -> Result<(), &'static str> {
    core::hint::black_box(MODE);
    if !ENABLED && !super::charge_trial::ENABLED && !super::system_charge::ENABLED {
        return Ok(());
    }
    for (node, key, value) in [
        (
            "/mt6356_gauge",
            "compatible",
            &b"mediatek,mt6356_gauge\0"[..],
        ),
        ("/battery", "R_FG_VALUE", &[0, 0, 0, 10][..]),
        ("/battery", "CAR_TUNE_VALUE", &[0, 0, 0, 93][..]),
    ] {
        if tree
            .required(node, key)
            .map_err(|_| "native power sensor DTB")?
            != value
        {
            return Err("native power sensor DTB differs");
        }
    }
    Ok(())
}
fn pause(now: u64) {
    super::feed();
    for _ in 0..4096 {
        if super::super::ticks().wrapping_sub(now) >= 650 {
            break;
        }
        core::hint::spin_loop();
    }
}
pub(super) fn analog(channel: Channel) -> Result<Analog, (u8, Error)> {
    let mut owner = Adc::new(channel);
    let mut bus = Bus::new(Role::Adc(channel));
    for _ in 0..4098 {
        let now = super::super::ticks();
        match owner.poll(&mut bus, now) {
            Ok(Some(value)) => return Ok(value),
            Ok(None) => pause(now),
            Err(e) => {
                let (phase, raw) = owner.diagnostic();
                let channel_code = match channel {
                    Channel::Battery => 1u64,
                    Channel::Thermistor => 2,
                    Channel::ThermistorSupply => 3,
                };
                super::trace::record(0x3c8, channel_code | u64::from(phase) << 8, u64::from(raw));
                return Err((phase, e));
            }
        }
    }
    Err((owner.diagnostic().0, Error::Timeout))
}
pub(super) fn gauge() -> Result<Gauge, (u8, Error)> {
    let mut owner = Current::new();
    let mut bus = Bus::new(Role::Gauge);
    for _ in 0..4098 {
        let now = super::super::ticks();
        match owner.poll(&mut bus, now) {
            Ok(Some(value)) => return Ok(value),
            Ok(None) => pause(now),
            Err(e) => {
                let (phase, control) = owner.diagnostic();
                super::trace::record(0x3c7, u64::from(phase), u64::from(control));
                return Err((phase, e));
            }
        }
    }
    Err((owner.diagnostic().0, Error::Timeout))
}
pub fn run() {
    if !ENABLED {
        return;
    }
    let start = super::super::ticks();
    let daif: u64;
    // SAFETY: observe the actual exception mask, without changing it.
    unsafe {
        core::arch::asm!("mrs {}, daif",out(reg)daif,options(nomem,nostack));
    }
    super::trace::record(0x3c0, 2, 3);
    super::trace::record(0x3c1, 100, 930);
    let mut adc_count = 0u64;
    let mut gauge_count = 0u64;
    let mut supply_count = 0u64;
    let mut error = 0u64;
    let mut error_phase = 0u64;
    let mut times = [0u64; 3];
    let lease = if daif & 0xc0 == 0xc0 {
        super::pmic_owner::take()
    } else {
        None
    };
    super::trace::record(0x3c3, daif, u64::from(lease.is_some()));
    if let Some(lease) = lease {
        let result = (|| {
            // Collect all ADC observations first, so an unavailable gauge
            // cannot discard independently completed voltage/NTC readings.
            for index in 0..3u32 {
                error_phase = 0x100 + u64::from(index) * 16;
                let voltage = analog(Channel::Battery)?;
                super::trace::record(
                    0x3e0 + index,
                    u64::from(voltage.raw),
                    u64::from(voltage.request_before),
                );
                error_phase += 1;
                let thermistor = analog(Channel::Thermistor)?;
                super::trace::record(
                    0x3e4 + index,
                    u64::from(thermistor.raw),
                    u64::from(thermistor.request_before),
                );
                times[index as usize] = super::super::ticks().wrapping_sub(start);
                super::trace::record(
                    0x3d0 + index * 4,
                    u64::from(voltage.raw) | u64::from(thermistor.raw) << 16,
                    u64::from(voltage.request_before) | u64::from(thermistor.request_before) << 16,
                );
                adc_count += 1;
            }
            for index in 0..3u32 {
                error_phase = 0x200 + u64::from(index) * 16;
                let sample = gauge()?;
                super::trace::record(
                    0x3d1 + index * 4,
                    u64::from(sample.raw),
                    sample.reference_microamps() as i64 as u64,
                );
                super::trace::record(
                    0x3d2 + index * 4,
                    u64::from(sample.initial_control),
                    u64::from(sample.final_control),
                );
                super::trace::record(
                    0x3d3 + index * 4,
                    times[index as usize],
                    super::super::ticks().wrapping_sub(start),
                );
                gauge_count += 1;
            }
            // New supply-channel qualification comes last: all proven ADC
            // and current samples remain available even if it is unavailable.
            for index in 0..3u32 {
                error_phase = 0x300 + u64::from(index) * 16;
                let supply = analog(Channel::ThermistorSupply)?;
                super::trace::record(
                    0x3f0 + index,
                    u64::from(supply.raw),
                    u64::from(supply.request_before),
                );
                supply_count += 1;
            }
            Ok::<(), (u8, Error)>(())
        })();
        if let Err((phase, e)) = result {
            error_phase |= u64::from(phase) << 32;
            error = 0x100 + e as u64;
            // A pending/uncertain WACS response cannot be consumed by another
            // owner. The early-armed Fastboot return survives the cold reset.
            core::mem::forget(lease);
        } else {
            drop(lease);
            error_phase = 0;
        }
    } else {
        error = 1;
    }
    super::trace::record(0x3c2, adc_count, gauge_count);
    super::trace::record(0x3c4, error_phase, error);
    super::trace::record(0x3c5, 0, 0);
    super::trace::record(0x3c6, super::super::ticks().wrapping_sub(start), 0);
    super::trace::record(0x3e8, supply_count, 0);
}
