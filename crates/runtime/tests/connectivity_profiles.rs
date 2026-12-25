use gen_app_contract::AppError;
use gen_hal::connectivity::{
    Ssid, WifiCredential, WifiSecurity,
    wifi::{Ipv4Config, MAX_PROFILES, ProfileId, SavedProfile},
};
use gen_runtime::connectivity_profiles::{MAX_ENCODED, WifiProfiles, WifiSecret};
use zeroize::Zeroizing;

fn profile(id: u64, security: WifiSecurity) -> SavedProfile {
    SavedProfile {
        id: ProfileId(id),
        ssid: Ssid::new(b"test network").unwrap(),
        security,
        hidden: true,
        auto_connect: true,
        priority: -3,
        credential_id: (security != WifiSecurity::Open).then_some(id),
        ipv4: Ipv4Config::Static {
            address: [10, 0, 0, 7],
            prefix: 24,
            gateway: Some([10, 0, 0, 1]),
            dns: [[1, 1, 1, 1], [0; 4]],
        },
    }
}

#[test]
fn round_trip_all_credentials_and_monotone_ids_after_forget() {
    let mut profiles = WifiProfiles::default();
    for (index, (security, secret)) in [
        (WifiSecurity::Open, WifiSecret::None),
        (
            WifiSecurity::Wpa2Personal,
            WifiSecret::Psk(Zeroizing::new([9; 32])),
        ),
        (
            WifiSecurity::Wpa3Personal,
            WifiSecret::Passphrase(Zeroizing::new(b"secret password".to_vec())),
        ),
        (
            WifiSecurity::EnterpriseTls,
            WifiSecret::EnterpriseIdentity(7),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let id = index as u64 + 1;
        assert_eq!(profiles.next_id(), Ok(ProfileId(id)));
        profiles.upsert(profile(id, security), secret).unwrap();
    }
    let restored = WifiProfiles::decode(&profiles.encode().unwrap()).unwrap();
    assert_eq!(restored.profiles(), profiles.profiles());
    assert!(matches!(
        restored.credential(ProfileId(1)),
        Ok(WifiCredential::None)
    ));
    assert!(
        matches!(restored.credential(ProfileId(2)), Ok(WifiCredential::Psk(value)) if value == &[9;32])
    );
    assert!(
        matches!(restored.credential(ProfileId(3)), Ok(WifiCredential::Passphrase(value)) if value == b"secret password")
    );
    assert!(matches!(
        restored.credential(ProfileId(4)),
        Ok(WifiCredential::EnterpriseIdentity(7))
    ));
    profiles.forget(ProfileId(2)).unwrap();
    assert_eq!(profiles.next_id(), Ok(ProfileId(5)));
    assert!(matches!(
        profiles.credential(ProfileId(2)),
        Err(AppError::NotFound)
    ));
    assert_eq!(
        WifiProfiles::decode(&profiles.encode().unwrap())
            .unwrap()
            .next_id(),
        Ok(ProfileId(5))
    );
    assert_eq!(
        profiles.upsert(profile(2, WifiSecurity::Open), WifiSecret::None),
        Err(AppError::Invalid)
    );
}

#[test]
fn malformed_and_truncated_tables_reject_without_returning_partial_credentials() {
    let mut profiles = WifiProfiles::default();
    profiles
        .upsert(
            profile(1, WifiSecurity::Wpa2Personal),
            WifiSecret::Psk(Zeroizing::new([9; 32])),
        )
        .unwrap();
    let encoded = profiles.encode().unwrap();
    for length in 0..encoded.len() {
        assert!(
            WifiProfiles::decode(&encoded[..length]).is_err(),
            "truncated at {length}"
        );
    }
    let mut bad = encoded.to_vec();
    bad.push(0);
    assert!(WifiProfiles::decode(&bad).is_err());
    for (offset, value) in [
        (0, 0),
        (6, 0),
        (14, 33),
        (15, 0),
        (23, 0),
        (36, 255),
        (37, 4),
    ] {
        let mut bad = encoded.to_vec();
        bad[offset] = value;
        assert!(WifiProfiles::decode(&bad).is_err(), "bad field at {offset}");
    }
    let mut duplicate = encoded.to_vec();
    duplicate.extend_from_slice(&encoded[15..]);
    duplicate[14] = 2;
    assert!(WifiProfiles::decode(&duplicate).is_err());
    assert!(WifiProfiles::decode(&vec![0; MAX_ENCODED + 1]).is_err());
}

#[test]
fn profile_validation_and_capacity_keep_previous_table_unchanged() {
    let mut profiles = WifiProfiles::default();
    let original = profiles.encode().unwrap();
    assert_eq!(
        profiles.upsert(profile(1, WifiSecurity::Wpa2Personal), WifiSecret::None),
        Err(AppError::Invalid)
    );
    assert_eq!(
        profiles.upsert(
            profile(1, WifiSecurity::Open),
            WifiSecret::Passphrase(Zeroizing::new(b"password".to_vec()))
        ),
        Err(AppError::Invalid)
    );
    let mut invalid = profile(1, WifiSecurity::Wpa2Personal);
    invalid.credential_id = Some(9);
    assert_eq!(
        profiles.upsert(invalid, WifiSecret::Psk(Zeroizing::new([1; 32]))),
        Err(AppError::Invalid)
    );
    assert_eq!(&*profiles.encode().unwrap(), &*original);
    for id in 1..=MAX_PROFILES as u64 {
        profiles
            .upsert(profile(id, WifiSecurity::Open), WifiSecret::None)
            .unwrap();
    }
    let full = profiles.encode().unwrap();
    assert!(full.len() <= MAX_ENCODED);
    assert_eq!(
        profiles.upsert(
            profile(MAX_PROFILES as u64 + 1, WifiSecurity::Open),
            WifiSecret::None
        ),
        Err(AppError::Capacity)
    );
    assert_eq!(&*profiles.encode().unwrap(), &*full);
}
