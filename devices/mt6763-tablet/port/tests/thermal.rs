#[cfg(test)]
mod tests {
    use ogen_t40_port::thermal::*;
    #[test]
    fn exact_firmware_conversion_vectors() {
        let mut compared = 0;
        let mut refused = 0;
        for line in include_str!("../../reference/thermistor-current.txt").lines() {
            let mut values = line.split_whitespace().map(|s| s.parse::<i32>().unwrap());
            let supply = values.next().unwrap() as u16;
            let voltage = values.next().unwrap() as u16;
            let current = values.next().unwrap();
            let expected = values.next().unwrap();
            assert!(values.next().is_none());
            match estimate(voltage, supply, current) {
                Ok(t) => {
                    assert_eq!(i32::from(t.celsius), expected);
                    compared += 1;
                }
                Err(Error::OutsideCurve) => {
                    assert!(expected == -40 || expected == 60);
                    refused += 1;
                }
                bad => panic!("unexpected result: {bad:?}"),
            }
        }
        assert_eq!(compared + refused, 126);
        assert!(compared > 100 && refused > 0);
    }
    #[test]
    fn invalid_inputs_never_substitute_room_temperature() {
        for supply in [0, 1, 2499, 3001, u16::MAX] {
            assert_eq!(estimate(820, supply, 0), Err(Error::Supply));
        }
        for voltage in [0, 2800, u16::MAX] {
            assert_eq!(estimate(voltage, 2800, 0), Err(Error::Voltage));
        }
        for current in [i32::MIN, -10_000_001, 10_000_001, i32::MAX] {
            assert_eq!(estimate(820, 2800, current), Err(Error::Current));
        }
        assert_eq!(estimate(1, 2800, 0), Err(Error::OutsideCurve));
        assert_eq!(estimate(2799, 2800, 0), Err(Error::OutsideCurve));
    }
    #[test]
    fn curve_is_monotone_in_raw_voltage() {
        for supply in [2500, 2800, 3000] {
            let mut last = None;
            for voltage in 1..supply {
                if let Ok(t) = estimate(voltage, supply, 0) {
                    if let Some(previous) = last {
                        assert!(t.celsius <= previous);
                    }
                    last = Some(t.celsius);
                }
            }
            assert_eq!(last, Some(-39));
        }
    }
}
