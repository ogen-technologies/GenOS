//! Board-specific NTC10k conversion from the exact retained MT6356 firmware.
//! Pure, allocation-free; no sensor value or estimate grants charging authority.
const CURVE: [(i16, u32); 21] = [
    (-40, 195_652),
    (-35, 148_171),
    (-30, 113_347),
    (-25, 87_559),
    (-20, 68_237),
    (-15, 53_650),
    (-10, 42_506),
    (-5, 33_892),
    (0, 27_219),
    (5, 22_021),
    (10, 17_926),
    (15, 14_674),
    (20, 12_081),
    (25, 10_000),
    (30, 8_315),
    (35, 6_948),
    (40, 5_834),
    (45, 4_917),
    (50, 4_161),
    (55, 3_535),
    (60, 3_014),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Supply,
    Current,
    Voltage,
    OutsideCurve,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Estimate {
    /// Firmware-equivalent integer degrees; not calibrated cell temperature.
    pub celsius: i16,
    pub resistance_ohms: u32,
    pub compensation_mv: i16,
}

/// Exact retained board values: 24 kohm pull-up, NTC10k curve, 75 + 100
/// compensation parameters, BIF absence. Supply is measured, never defaulted.
/// Positive current means charging. The result itself never enables charge.
pub fn estimate(voltage_mv: u16, supply_mv: u16, current_ua: i32) -> Result<Estimate, Error> {
    if !(2500..=3000).contains(&supply_mv) {
        return Err(Error::Supply);
    }
    if !(-10_000_000..=10_000_000).contains(&current_ua) {
        return Err(Error::Current);
    }
    if voltage_mv == 0 || voltage_mv >= supply_mv {
        return Err(Error::Voltage);
    }
    // Original getter rounds to 0.1mA, caller truncates to mA, then converts
    // the 175 calibration units to mV. Signed division truncates toward zero.
    let compensation = -(i64::from(current_ua) / 1000 * 175 / 10_000);
    let corrected = i64::from(voltage_mv) + compensation;
    if corrected <= 0 {
        return Err(Error::Voltage);
    }
    let resistance = 24_000 * corrected / i64::from(supply_mv - voltage_mv);
    if !(i64::from(CURVE[20].1)..=i64::from(CURVE[0].1)).contains(&resistance) {
        // The reference driver clamps to -40/60. Charging must distinguish
        // out-of-model/open/short inputs instead of publishing a valid endpoint.
        return Err(Error::OutsideCurve);
    }
    for pair in CURVE.windows(2) {
        let [(cold, high), (hot, low)] = [pair[0], pair[1]];
        if i64::from(low) <= resistance && resistance <= i64::from(high) {
            let numerator = (resistance - i64::from(low)) * i64::from(cold)
                + (i64::from(high) - resistance) * i64::from(hot);
            return Ok(Estimate {
                celsius: (numerator / i64::from(high - low)) as i16,
                resistance_ohms: resistance as u32,
                compensation_mv: compensation as i16,
            });
        }
    }
    Err(Error::OutsideCurve)
}
