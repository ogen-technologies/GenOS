use gen_telephony::{Error, SecretDigits, at, esim, sms, uicc};

fn hex(s: &str) -> Vec<u8> {
    let mut bytes = vec![0; s.len() / 2];
    sms::decode_hex(s.as_bytes(), &mut bytes).unwrap();
    bytes
}
fn deliver_from_submit(pdu: &sms::SubmitPdu) -> Vec<u8> {
    let p = pdu.as_bytes();
    let address_len = 2 + (p[2] as usize).div_ceil(2);
    let mut result = vec![p[0] & 0x40];
    result.extend_from_slice(&p[2..2 + address_len]);
    result.extend_from_slice(&p[2 + address_len..4 + address_len]);
    result.extend_from_slice(&[0x62, 0x11, 0x51, 0x21, 0x43, 0x65, 0x00]);
    result.extend_from_slice(&p[4 + address_len..]);
    result
}
#[test]
fn known_gsm7_submit_vector_and_receive() {
    let pdu = sms::encode_submit("+1234567890", "hello", sms::SubmitOptions::default()).unwrap();
    assert_eq!(pdu.as_bytes(), hex("01000A912143658709000005E8329BFD06"));
    let decoded = sms::decode_deliver(&deliver_from_submit(&pdu)).unwrap();
    assert_eq!(decoded.text.as_str(), "hello");
    assert_eq!(decoded.origin.as_str(), "+1234567890");
}
#[test]
fn complete_default_alphabet_and_extensions_roundtrip() {
    let text = "@£$¥èéùìòÇ\nØø\rÅåΔ_ΦΓΛΩΠΨΣΘΞÆæßÉ¡ÄÖÑÜ§¿äöñüà^{}\\[~]|€\u{c}";
    let pdu = sms::encode_submit("123", text, sms::SubmitOptions::default()).unwrap();
    assert_eq!(
        sms::decode_deliver(&deliver_from_submit(&pdu))
            .unwrap()
            .text
            .as_str(),
        text
    );
}
#[test]
fn gsm7_escape_and_ucs2_payload_limits() {
    assert!(sms::encode_submit("123", &"€".repeat(80), sms::SubmitOptions::default()).is_ok());
    assert_eq!(
        sms::encode_submit("123", &"€".repeat(81), sms::SubmitOptions::default()).unwrap_err(),
        Error::Bounds
    );
    let text = "通信".repeat(35);
    let p = sms::encode_submit("123", &text, sms::SubmitOptions::default()).unwrap();
    assert_eq!(
        sms::decode_deliver(&deliver_from_submit(&p))
            .unwrap()
            .text
            .as_str(),
        text
    );
    assert!(sms::encode_submit("123", &"界".repeat(71), sms::SubmitOptions::default()).is_err());
    assert_eq!(
        sms::encode_submit("123", "🙂", sms::SubmitOptions::default()).unwrap_err(),
        Error::Unsupported
    );
}
#[test]
fn concatenation_padding_is_correct_for_8_and_16_bit_headers() {
    for wide in [false, true] {
        let concat = sms::Concatenation {
            reference: 17,
            total: 3,
            part: 2,
            wide,
        };
        let p = sms::encode_submit(
            "+12345",
            "hello € world",
            sms::SubmitOptions {
                concatenation: Some(concat),
                ..Default::default()
            },
        )
        .unwrap();
        let d = sms::decode_deliver(&deliver_from_submit(&p)).unwrap();
        assert_eq!(d.text.as_str(), "hello € world");
        assert_eq!(d.concatenation, Some(concat));
    }
}
#[test]
fn multipart_keeps_one_alphabet_and_whole_escape_characters() {
    for text in [
        format!("{}€{}", "a".repeat(151), "a".repeat(150)),
        format!("{}界", "a".repeat(140)),
    ] {
        let parts = sms::encode_multipart("+12345", &text, 0x1234, true).unwrap();
        assert!(parts.len() > 1);
        let mut restored = String::new();
        let mut alphabet = None;
        for i in 0..parts.len() {
            let d = sms::decode_deliver(&deliver_from_submit(parts.get(i).unwrap())).unwrap();
            if let Some(a) = alphabet {
                assert_eq!(d.alphabet, a);
            }
            alphabet = Some(d.alphabet);
            assert_eq!(d.concatenation.unwrap().part, (i + 1) as u8);
            restored.push_str(d.text.as_str());
        }
        assert_eq!(restored, text);
    }
    assert!(sms::encode_multipart("123", &"x".repeat(152 * 8 + 1), 0, true).is_err());
}
#[test]
fn all_truncated_deliver_pdus_are_rejected() {
    let p = sms::encode_submit("+12345", "test €", sms::SubmitOptions::default()).unwrap();
    let bytes = deliver_from_submit(&p);
    for n in 0..bytes.len() {
        assert!(
            sms::decode_deliver(&bytes[..n]).is_err(),
            "accepted prefix {n}"
        );
    }
    let mut extra = bytes.clone();
    extra.push(0);
    assert!(sms::decode_deliver(&extra).is_err());
}
#[test]
fn bad_address_timestamp_header_and_dcs_are_rejected() {
    let p = sms::encode_submit("12345", "test", sms::SubmitOptions::default()).unwrap();
    let bytes = deliver_from_submit(&p);
    let mut v = bytes.clone();
    v[5] &= 0x0f;
    assert!(sms::decode_deliver(&v).is_err());
    let mut v = bytes.clone();
    v[8] = 0xff;
    assert!(sms::decode_deliver(&v).is_err());
    let mut v = bytes.clone();
    v[7] = 0x20;
    assert_eq!(sms::decode_deliver(&v).unwrap_err(), Error::Unsupported);
    let mut v = bytes;
    v[0] |= 0x40;
    let last = v.len() - 4;
    v[last] = 255;
    assert!(sms::decode_deliver(&v).is_err());
}
#[test]
fn status_report_classifies_without_broadcasting_recipient() {
    let bytes = hex("02040A912143658709621151214365006211512153650000");
    let report = sms::decode_status_report(&bytes).unwrap();
    assert_eq!(report.reference, 4);
    assert_eq!(report.category, sms::DeliveryStatus::Delivered);
    assert!(!format!("{report:?}").contains("1234567890"));
    for n in 0..bytes.len() {
        assert!(sms::decode_status_report(&bytes[..n]).is_err());
    }
}
#[test]
fn hex_invalid_is_atomic() {
    let mut out = [0xaa; 4];
    assert!(sms::decode_hex(b"000Z", &mut out).is_err());
    assert_eq!(out, [0xaa; 4]);
}
#[test]
fn at_overflow_and_bad_bytes_drop_whole_line() {
    let mut d = at::Decoder::new();
    for _ in 0..at::MAX_LINE + 10 {
        assert!(d.push(b'A').is_none());
    }
    assert!(d.push(b'\n').unwrap().is_err());
    for b in b"OK\r\n" {
        if let Some(result) = d.push(*b) {
            let at::Frame::Line(text) = result.unwrap() else {
                panic!()
            };
            assert_eq!(
                at::parse(text.as_str()).unwrap(),
                at::Response::Terminal(at::Terminal::Ok)
            );
        }
    }
    for b in b"bad\0OK\n" {
        if let Some(result) = d.push(*b) {
            assert!(result.is_err());
        }
    }
}
#[test]
fn at_prompt_requires_an_expected_transaction() {
    let mut d = at::Decoder::new();
    assert!(d.push(b'>').is_none());
    d.reset();
    d.expect_prompt(true);
    assert_eq!(d.push(b'>'), Some(Ok(at::Frame::SmsPrompt)));
    assert!(d.push(b'>').is_none());
}
#[test]
fn at_structured_responses_and_unsolicited_events() {
    assert_eq!(
        at::parse("+CMS ERROR: 500").unwrap(),
        at::Response::CmsError(500)
    );
    assert_eq!(
        at::parse("+CMGS: 42").unwrap(),
        at::Response::SmsSubmitted(42)
    );
    assert_eq!(
        at::parse("+CEREG: 2,5,\"01AB\",\"002F\",7").unwrap(),
        at::Response::Registration {
            domain: at::RegistrationDomain::Eps,
            status: 5
        }
    );
    assert_eq!(
        at::parse("+CEREG: 1,\"01AB\",\"002F\",7").unwrap(),
        at::Response::Registration {
            domain: at::RegistrationDomain::Eps,
            status: 1
        }
    );
    assert_eq!(
        at::parse("+CLCC: 1,1,4,0,0,\"+3312345\",145").unwrap(),
        at::Response::Call {
            index: 1,
            incoming: true,
            status: 4,
            voice: true,
            multiparty: false
        }
    );
    assert!(at::parse("+CMTI: \"SM\",12,").is_err());
    assert!(at::parse("+CMGS: 256").is_err());
    assert!(at::parse("OK\rATH").is_err());
}
#[test]
fn pin_apdu_is_padded_and_retry_status_is_observed() {
    let pin = SecretDigits::pin("1234").unwrap();
    let apdu = uicc::verify_pin(0, 1, &pin).unwrap();
    assert_eq!(
        apdu.as_bytes(),
        &[
            0, 0x20, 0, 1, 8, b'1', b'2', b'3', b'4', 0xff, 0xff, 0xff, 0xff
        ]
    );
    assert!(!format!("{apdu:?}").contains("1234"));
    assert_eq!(
        uicc::response(&[0x63, 0xc2]).unwrap().status,
        uicc::Status::VerificationFailed { remaining: 2 }
    );
    assert_eq!(
        uicc::response(&[0x6c, 0]).unwrap().status,
        uicc::Status::WrongLength(256)
    );
}
#[test]
fn aka_parses_keys_and_resynchronization_without_implementing_fake_auth() {
    let mut data = vec![0xdb, 8];
    data.extend_from_slice(&[0x11; 8]);
    data.push(16);
    data.extend_from_slice(&[0x22; 16]);
    data.push(16);
    data.extend_from_slice(&[0x33; 16]);
    data.extend_from_slice(&[0x90, 0]);
    let result = uicc::decode_aka(&data).unwrap();
    if let uicc::AkaResult::Success(ref keys) = result {
        assert_eq!(keys.res(), &[0x11; 8]);
        assert_eq!(keys.ck(), &[0x22; 16]);
        assert_eq!(keys.ik(), &[0x33; 16]);
    } else {
        panic!()
    }
    for n in 0..data.len() {
        assert!(uicc::decode_aka(&data[..n]).is_err());
    }
    let mut auts = vec![0xdc, 14];
    auts.extend_from_slice(&[0x55; 14]);
    auts.extend_from_slice(&[0x90, 0]);
    assert!(matches!(
        uicc::decode_aka(&auts),
        Ok(uicc::AkaResult::Resynchronize(_))
    ));
}
#[test]
fn activation_code_is_bounded_and_redacted() {
    let a = esim::ActivationCode::parse("LPA:1$smdp.example.org$activation-secret").unwrap();
    assert_eq!(a.server(), "smdp.example.org");
    assert_eq!(a.matching_id(), "activation-secret");
    assert!(!format!("{a:?}").contains("activation-secret"));
    for s in [
        "LPA:1$https://evil/$id",
        "1$host$",
        "1$-host$id",
        "1$host$id$ignored",
        "1$host$id\r\n",
    ] {
        assert!(esim::ActivationCode::parse(s).is_err(), "{s}");
    }
}
#[test]
fn tlv_rejects_noncanonical_lengths_indefinite_values_and_budget_exhaustion() {
    let mut reader = esim::TlvReader::new(&[0xbf, 0x2d, 3, 1, 2, 3, 0x5a, 1, 4], 32, 2).unwrap();
    assert_eq!(reader.read().unwrap().unwrap().value, &[1, 2, 3]);
    assert_eq!(reader.read().unwrap().unwrap().tag, 0x5a);
    assert_eq!(reader.read().unwrap(), None);
    for bytes in [
        &[0x5a, 0x80][..],
        &[0x5a, 0x81, 1, 7],
        &[0x5a, 3, 1],
        &[0xbf, 0x80, 0, 0],
        &[0x5a, 0x82, 0, 128],
    ] {
        let mut r = esim::TlvReader::new(bytes, 32, 2).unwrap();
        assert!(r.read().is_err());
        assert!(r.read().is_err());
    }
    let mut r = esim::TlvReader::new(&[0x5a, 0, 0x5a, 0], 32, 1).unwrap();
    r.read().unwrap();
    assert_eq!(r.read(), Err(Error::Bounds));
}
#[test]
fn arbitrary_untrusted_inputs_do_not_panic() {
    let mut seed = 1234567u64;
    for len in 0..220 {
        for _ in 0..20 {
            let mut data = vec![0; len];
            for b in &mut data {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                *b = seed as u8;
            }
            let _ = sms::decode_deliver(&data);
            let _ = sms::decode_status_report(&data);
            let _ = uicc::decode_aka(&data);
            let mut reader = esim::TlvReader::new(&data, 256, 16).unwrap();
            while matches!(reader.read(), Ok(Some(_))) {}
            let mut at = at::Decoder::new();
            for byte in data {
                let _ = at.push(byte);
            }
            let _ = at.push(b'\n');
        }
    }
}
