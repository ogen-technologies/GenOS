use gen_app_contract::{
    Text,
    connectivity::{SecretInput, esim::*},
};
#[test]
fn activation_capacity_is_separate_from_wifi_and_confirmation_and_stays_bounded() {
    let activation = format!("LPA:1${}${}", "a".repeat(253), "b".repeat(256));
    assert_eq!(activation.len(), ACTIVATION_BYTES);
    let secret = SecretInput::esim(&activation, &"9".repeat(CONFIRMATION_BYTES)).unwrap();
    assert_eq!(secret.secret(), activation);
    assert!(SecretInput::esim(&(activation + "!"), "").is_err());
    assert!(SecretInput::new("ssid", &"x".repeat(129), "").is_err());
    assert_eq!(core::mem::size_of::<SecretInput>(), 608);
}
#[test]
fn offer_requires_observed_card_nonzero_identity_and_matching_consent_phase() {
    let mut s = Snapshot {
        generation: 1,
        revision: 1,
        allowed: true,
        ..Default::default()
    };
    assert!(s.valid(), "absent eUICC is truthful");
    s.cards[0] = Some(Card {
        id: 3,
        slot: 0,
        port: 0,
        can_install: true,
        can_manage: true,
    });
    assert!(s.valid(), "empty eUICC does not require ready subscription");
    s.pending = Some(Pending {
        operation: 8,
        revision: 1,
        euicc: 3,
        phase: Phase::AwaitConsent,
        can_cancel: true,
        can_recover: false,
    });
    assert!(!s.valid());
    s.offer = Some(Offer {
        operator: Text::literal("Carrier"),
        profile: Text::literal("Profile"),
        confirmation_required: true,
    });
    assert!(s.valid());
    s.pending.as_mut().unwrap().phase = Phase::Complete;
    assert!(!s.valid());
    s.clear_private();
    assert!(s.offer.is_none() && s.pending.is_none());
    assert!(s.valid());
    s.cards[1] = s.cards[0];
    assert!(!s.valid(), "duplicate eUICC identity");
}
