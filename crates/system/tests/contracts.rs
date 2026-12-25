use gen_system::{account::*, credential::*, locale::*, setup::*, time::TimeZone};

#[test]
fn settings_are_versioned_bounded_and_round_trip_every_zone() {
    for i in 0..TimeZone::count() {
        let settings = Settings {
            timezone: TimeZone::at(i).unwrap(),
            language: Language::English,
            keyboard: KeyboardLayout::Qwerty,
            ..Settings::DEFAULT
        };
        assert_eq!(Settings::decode(&settings.encode()), Ok(settings));
    }
    let mut bytes = Settings::DEFAULT.encode();
    bytes[63] = 255;
    assert!(Settings::decode(&bytes).is_err());
}
#[test]
fn settings_v1_remain_readable_and_v2_authenticates_only_bounded_idle_policies() {
    use gen_system::power::AutoLock;
    let mut old = Settings::DEFAULT.encode();
    old[4] = 1;
    old[63] = 0;
    assert_eq!(
        Settings::decode(&old).unwrap().auto_lock,
        AutoLock::TwoMinutes
    );
    for mode in [
        AutoLock::Seconds30,
        AutoLock::Minute,
        AutoLock::TwoMinutes,
        AutoLock::FiveMinutes,
    ] {
        let settings = Settings {
            auto_lock: mode,
            ..Settings::DEFAULT
        };
        assert_eq!(Settings::decode(&settings.encode()), Ok(settings));
    }
    for mode in [0, 5, 255] {
        let mut bad = Settings::DEFAULT.encode();
        bad[63] = mode;
        assert!(Settings::decode(&bad).is_err());
    }
}
#[test]
fn iana_rules_cover_dst_non_hour_offsets_and_future_years() {
    let paris = TimeZone::PARIS;
    assert_eq!(paris.offset(1774745999), Some(3600)); // 2026-03-29 00:59:59 UTC
    assert_eq!(paris.offset(1774746000), Some(7200));
    assert_eq!(
        TimeZone::find("Asia/Kathmandu").unwrap().offset(1774746000),
        Some(20700)
    );
    assert_eq!(paris.offset(4102444800), Some(3600)); // January 2100
    assert_eq!(paris.offset(4118083200), Some(7200)); // July 2100
}
#[test]
fn short_credentials_do_not_bypass_method_validation() {
    assert!(Method::Pin.validate(b"1234").is_err());
    assert!(Method::Pin.validate(b"1234567a").is_err());
    assert!(Method::Pattern.validate(&[0, 1, 2, 5, 4]).is_err());
    assert!(Method::Pattern.validate(&[0, 1, 2, 5, 4, 3]).is_ok());
    assert_eq!(Method::Passphrase as u8, 0);
    assert_eq!(Method::Pin as u8, 1);
    assert_eq!(Method::Pattern as u8, 3);
    assert_eq!(Method::decode(2), Err(gen_system::Error::Invalid));
    assert!(Method::decode(4).is_err());
}
#[test]
fn guest_features_and_unavailable_identity_never_fake_authentication() {
    assert!(!Session::Guest.permits(Feature::SaveContact, true, true));
    assert!(!Session::Guest.permits(Feature::Cloud, true, true));
    let account = Session::Account(AccountId([7; 32]));
    assert!(account.permits(Feature::PersistentData, false, false));
    assert!(!account.permits(Feature::Cloud, true, false));
    assert!(valid_address("alice@ogen-technologies.com"));
    assert!(!valid_address("alice@ogen-technologies.com.evil"));
    assert!(!valid_address("a@b@ogen-technologies.com"));
    let mut gateway = UnavailableGateway;
    assert!(
        gateway
            .register(
                "alice@ogen-technologies.com",
                &DeviceIdentity {
                    id: [0; 32],
                    strength: IdentityStrength::Development
                },
                [0; 32]
            )
            .is_err()
    );
    assert!(gateway.request_code("alice@ogen-technologies.com").is_err());
    let mut code = *b"123456";
    assert!(
        gateway
            .verify_code(
                &LoginChallenge {
                    id: [0; 32],
                    expires_in: 60
                },
                &mut code
            )
            .is_err()
    );
    assert_eq!(code, [0; 6]);
}
#[test]
fn secret_text_edits_are_atomic_and_utf8_safe_at_the_capacity_limit() {
    let mut secret = Secret::new();
    for _ in 0..127 {
        secret.push(b'a').unwrap();
    }
    assert!(secret.push_char('é').is_err());
    assert_eq!(secret.as_bytes().len(), 127);
    secret.pop_char();
    secret.push_char('é').unwrap();
    assert_eq!(secret.as_bytes().len(), 128);
    secret.pop_char();
    assert_eq!(secret.as_bytes().len(), 126);
    assert!(core::str::from_utf8(secret.as_bytes()).is_ok());
}
