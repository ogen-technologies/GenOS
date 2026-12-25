use gen_telephony::{Error, SubscriptionId, carrier::*};

fn binding() -> Binding {
    Binding::new(SubscriptionId::from_raw(1).unwrap(), 7).unwrap()
}

#[test]
fn profiles_bind_each_role_to_explicit_sim_and_generation() {
    let settings = MmsSettings::new(
        HttpUrl::new("http://mmsc.example/mms").unwrap(),
        None,
        65536,
    )
    .unwrap();
    let profile = Profile::new(
        binding(),
        4,
        "operator.example",
        Roles::one(Role::Internet).with(Role::Mms),
        IpFamily::Dual,
        None,
        Some(settings),
    )
    .unwrap();
    assert!(profile.select(binding(), Role::Mms).is_ok());
    assert!(profile.select(binding(), Role::Internet).is_ok());
    assert_eq!(
        profile.select(binding(), Role::Ims),
        Err(Error::Unsupported)
    );
    assert_eq!(
        profile.select(
            Binding {
                modem_epoch: 8,
                ..binding()
            },
            Role::Mms
        ),
        Err(Error::Stale)
    );
    assert_eq!(
        profile.select(
            Binding {
                subscription: SubscriptionId::from_raw(2).unwrap(),
                ..binding()
            },
            Role::Mms
        ),
        Err(Error::Stale)
    );
    assert_eq!(profile.apn(), "operator.example");
    assert_eq!(profile.family(), IpFamily::Dual);
}

#[test]
fn invalid_or_ambiguous_apn_configuration_is_rejected() {
    for apn in [
        "",
        ".apn",
        "apn.",
        "a..b",
        "-apn",
        "apn-",
        "apn\r\nATD1",
        "opérator",
        "a_b",
    ] {
        assert!(
            Profile::new(
                binding(),
                1,
                apn,
                Roles::one(Role::Internet),
                IpFamily::V4,
                None,
                None
            )
            .is_err(),
            "{apn:?}"
        );
    }
    assert!(
        Profile::new(
            binding(),
            0,
            "apn",
            Roles::one(Role::Internet),
            IpFamily::V4,
            None,
            None
        )
        .is_err()
    );
    assert!(
        Profile::new(
            binding(),
            1,
            "apn",
            Roles::one(Role::Mms),
            IpFamily::V4,
            None,
            None
        )
        .is_err()
    );
    assert!(Binding::new(SubscriptionId::from_raw(1).unwrap(), 0).is_err());
    assert!(
        Profile::new(
            Binding {
                modem_epoch: 0,
                ..binding()
            },
            1,
            "apn",
            Roles::one(Role::Ims),
            IpFamily::V6,
            None,
            None
        )
        .is_err()
    );
}

#[test]
fn credentials_are_redacted_and_explicitly_erasable() {
    let mut credentials =
        Credentials::new(AuthMethod::PapOrChap, b"subscriber", b"private-password").unwrap();
    assert_eq!(credentials.password(), b"private-password");
    assert_eq!(credentials.method(), AuthMethod::PapOrChap);
    assert!(!format!("{credentials:?}").contains("private-password"));
    credentials.clear();
    assert!(credentials.username().is_empty());
    assert!(credentials.password().is_empty());
    assert!(Credentials::new(AuthMethod::Pap, b"x\r", b"y").is_err());
    assert!(Credentials::new(AuthMethod::Chap, b"x", &[1; 128]).is_err());
}

#[test]
fn urls_and_proxies_validate_authority_ports_and_uri_grammar() {
    let url = HttpUrl::new("https://[2001:db8::1]:8443/path?q=a%20b").unwrap();
    assert_eq!(url.host(), "2001:db8::1");
    assert_eq!(url.port(), 8443);
    assert!(url.tls());
    assert!(HttpUrl::new("http://192.0.2.1/mms").is_ok());
    assert!(Proxy::new("2001:db8::2", 8080).is_ok());
    assert!(Proxy::new("mmsc.example", 0).is_err());
    assert!(Proxy::new("user@proxy", 80).is_err());
    for value in [
        "file:///mms",
        "http:///x",
        "http://u:p@host/x",
        "http://host:0/x",
        "http://host:65536/x",
        "http://host:/x",
        "http://host/x#frag",
        "http://host/x\r\nHeader:y",
        "http://host/%x0",
        "http://host/%0",
        "http://host/é",
        "http://host/a b",
        "http://a..b/x",
        "http://[fe80::1%eth0]/",
        "http://127.1/x",
        "http://010.1.2.3/x",
        "http://host\\attacker/x",
        "http://[::1]evil/x",
        "http://[::1]:+80/x",
    ] {
        assert!(HttpUrl::new(value).is_err(), "accepted {value:?}");
    }
}

#[test]
fn notification_does_not_grant_cross_origin_or_downgrade_access() {
    let settings = MmsSettings::new(
        HttpUrl::new("https://MMSC.example/mm1").unwrap(),
        None,
        1024,
    )
    .unwrap();
    assert!(settings.permits(&HttpUrl::new("https://mmsc.example:443/message/id").unwrap()));
    for value in [
        "http://mmsc.example/message",
        "https://mmsc.example:444/message",
        "https://attacker.example/message",
    ] {
        assert!(!settings.permits(&HttpUrl::new(value).unwrap()));
    }
    assert!(MmsSettings::new(HttpUrl::new("http://mmsc.example").unwrap(), None, 0).is_err());
    assert!(
        MmsSettings::new(
            HttpUrl::new("http://mmsc.example").unwrap(),
            None,
            gen_telephony::mms::MAX_PDU + 1
        )
        .is_err()
    );
}

#[test]
fn bounded_configuration_memory() {
    assert!(core::mem::size_of::<Profile>() <= 1400);
    assert!(core::mem::size_of::<Credentials>() <= 280);
}
