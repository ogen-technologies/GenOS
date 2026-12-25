use gen_app_contract::{
    AppError, Text,
    telephony_request::{Request, WIRE_BYTES},
};

#[test]
fn bounded_typed_request_round_trips_without_caller_or_subscription_fields() {
    for request in [
        Request::Dial {
            number: Text::literal("+33123456789"),
        },
        Request::Sms {
            number: Text::literal("12345"),
            text: Text::literal("Bonjour été"),
        },
    ] {
        let mut wire = [0; WIRE_BYTES];
        let n = request.encode(&mut wire).unwrap();
        let decoded = Request::decode(&wire[..n]).unwrap();
        let mut copy = [0; WIRE_BYTES];
        assert_eq!(decoded.encode(&mut copy), Ok(n));
        assert_eq!(wire, copy);
        for length in 0..n {
            assert!(Request::decode(&wire[..length]).is_err());
        }
        assert!(Request::decode(&wire[..n + 1]).is_err());
        wire[4] = 99;
        assert!(Request::decode(&wire[..n]).is_err());
    }
}

#[test]
fn invalid_numbers_empty_sms_and_invalid_text_are_rejected_before_encoding() {
    for number in ["", "+", "#*", "123+4", "12\n3", "ATD123;", "12 34"] {
        assert_eq!(
            Request::Dial {
                number: Text::literal(number)
            }
            .validate(),
            Err(AppError::Invalid)
        );
    }
    for text in ["", "control\u{0}", "mislead\u{202e}"] {
        assert_eq!(
            Request::Sms {
                number: Text::literal("123"),
                text: Text::literal(text)
            }
            .validate(),
            Err(AppError::Invalid)
        );
    }
    let request = Request::Dial {
        number: Text::literal("123"),
    };
    let mut short = [7; 4];
    assert_eq!(request.encode(&mut short), Err(AppError::Capacity));
    assert_eq!(short, [7; 4]);
    assert!(Request::decode(&[0; WIRE_BYTES + 1]).is_err());
}

#[test]
fn explicit_intents_distinguish_equal_content_and_keep_the_abi_bound() {
    use gen_app_contract::telephony_request::{Envelope, IntentId};
    let request = Request::Sms {
        number: Text::new(&"1".repeat(64)).unwrap(),
        text: Text::new(&"a".repeat(160)).unwrap(),
    };
    let first = IntentId::from_bytes([1; 16]).unwrap();
    let second = IntentId::from_bytes([2; 16]).unwrap();
    assert_ne!(first, second);
    let mut wire = [0; WIRE_BYTES];
    let n = Envelope::encode_request(first, &request, &mut wire).unwrap();
    assert_eq!(n, 247);
    let decoded = Envelope::decode(&wire[..n]).unwrap();
    assert_eq!(decoded.intent, first);
    let mut again = [0; WIRE_BYTES];
    assert_eq!(decoded.encode(&mut again), Ok(n));
    assert_eq!(wire, again);
    assert!(Request::decode(&wire[..n]).is_err());
    for length in 0..n {
        assert!(Envelope::decode(&wire[..length]).is_err());
    }
    assert!(Envelope::decode(&wire[..n + 1]).is_err());
    Envelope::encode_request(second, &request, &mut again).unwrap();
    assert_eq!(&wire[20..n], &again[20..n]);
    assert_eq!(Envelope::decode(&again[..n]).unwrap().intent, second);
    wire[4..20].fill(0);
    assert!(Envelope::decode(&wire[..n]).is_err());
    let mut short = [7; 246];
    assert_eq!(
        Envelope::encode_request(first, &request, &mut short),
        Err(AppError::Capacity)
    );
    assert!(short.iter().all(|b| *b == 7));
}

#[test]
fn status_wire_rejects_ambiguous_tokens_phases_and_trailing_bytes() {
    use gen_app_contract::telephony_request::{IntentPhase, IntentStatus, STATUS_BYTES};
    let mut journal = [1; 40];
    journal[32..].copy_from_slice(&129u64.to_le_bytes());
    for phase in [
        IntentPhase::Queued,
        IntentPhase::Submitted,
        IntentPhase::Unknown,
        IntentPhase::Delivered,
    ] {
        for id in [None, Some(journal)] {
            let status = IntentStatus { phase, journal: id };
            let mut bytes = [0; STATUS_BYTES];
            assert_eq!(status.encode(&mut bytes), Ok(STATUS_BYTES));
            let decoded = IntentStatus::decode(&bytes).unwrap();
            assert_eq!(decoded.phase, phase);
            assert_eq!(decoded.journal, id);
            for end in 0..STATUS_BYTES {
                assert!(IntentStatus::decode(&bytes[..end]).is_err());
            }
            for at in [0, 4, 5, 6, 7] {
                let mut bad = bytes;
                bad[at] = 255;
                assert!(IntentStatus::decode(&bad).is_err());
            }
        }
    }
    let mut bytes = [0; STATUS_BYTES];
    IntentStatus {
        phase: IntentPhase::Queued,
        journal: None,
    }
    .encode(&mut bytes)
    .unwrap();
    bytes[8] = 1;
    assert!(IntentStatus::decode(&bytes).is_err());
    assert!(
        IntentStatus {
            phase: IntentPhase::Submitted,
            journal: Some([0; 40])
        }
        .encode(&mut bytes)
        .is_err()
    );
    assert!(IntentStatus::decode(&[0; STATUS_BYTES + 1]).is_err());
}
