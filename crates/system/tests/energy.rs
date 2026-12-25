use gen_system::{energy, graphics::Mode, setup::Settings};

#[test]
fn policy_is_explicit_versioned_and_independent_of_graphics_and_security() {
    assert_eq!(energy::CPU_CAPACITY_PPM, 300_000);
    assert_eq!(energy::PRESENTATION_INTERVAL_US, 33_334);
    assert!(energy::PRESENTATION_INTERVAL_US * u64::from(energy::PRESENTATION_HZ) >= 1_000_000);
    for mode in Mode::ALL {
        for enabled in [false, true] {
            let settings = Settings {
                graphics: mode,
                energy_saver: enabled,
                ..Settings::DEFAULT
            };
            assert_eq!(Settings::decode(&settings.encode()), Ok(settings));
            assert_eq!(
                energy::decode_record(&energy::encode_record(enabled)),
                Some(enabled)
            );
            let legacy = Settings::decode(&settings.encode_legacy()).unwrap();
            assert!(!legacy.energy_saver);
            assert_eq!(legacy.auto_lock, settings.auto_lock);
            assert_eq!(legacy.reduced_motion, settings.reduced_motion);
        }
    }
    assert_eq!(energy::graphics(true, Mode::Maximum), Mode::Balanced);
    assert_eq!(energy::graphics(true, Mode::Low), Mode::Low);
    let mut bad = energy::encode_record(true);
    bad[15] = 1;
    assert_eq!(energy::decode_record(&bad), None);
    bad = energy::encode_record(false);
    bad[5] = 2;
    assert_eq!(energy::decode_record(&bad), None);
    let mut settings = Settings::DEFAULT.encode();
    settings[7] |= 8;
    assert!(
        Settings::decode(&settings).is_err(),
        "old versions cannot smuggle new flags"
    );
}
