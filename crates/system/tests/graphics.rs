use gen_system::{graphics::Mode, setup::Settings};
#[test]
fn new_modes_round_trip_and_previous_settings_keep_the_maximum_default() {
    for mode in Mode::ALL {
        let s = Settings {
            graphics: mode,
            ..Settings::DEFAULT
        };
        assert_eq!(Settings::decode(&s.encode()), Ok(s));
        assert_eq!(Mode::decode_record(&mode.encode_record()), Some(mode));
        assert_eq!(s.encode_legacy()[4], 2);
        assert_eq!(
            Settings::decode(&s.encode_legacy()).unwrap().graphics,
            Mode::Maximum
        );
    }
    let mut bytes = Settings {
        graphics: Mode::Low,
        ..Settings::DEFAULT
    }
    .encode();
    bytes[62] = 3;
    assert!(Settings::decode(&bytes).is_err());
    let mut bytes = Mode::Balanced.encode_record();
    bytes[15] = 1;
    assert!(Mode::decode_record(&bytes).is_none());
}
