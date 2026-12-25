use gen_ims::{Error, sms::*};
#[test]
fn independent_rp_vectors_and_direction_are_enforced() {
    let centre = ServiceCentre::new("+12345678901").unwrap();
    let mut out = [0; 248];
    assert_eq!(
        submit(7, &centre, &[1, 23, 0], &mut out).unwrap(),
        &[
            0, 7, 0, 7, 0x91, 0x21, 0x43, 0x65, 0x87, 0x09, 0xf1, 3, 1, 23, 0
        ]
    );
    assert_eq!(
        parse(&[3, 7]),
        Ok(Incoming::Ack {
            reference: 7,
            report: None
        })
    );
    assert_eq!(
        parse(&[5, 7, 1, 42]),
        Ok(Incoming::Error {
            reference: 7,
            cause: 42,
            report: None
        })
    );
    assert_eq!(
        parse(&[3, 7, 0x41, 2, 1, 0]),
        Ok(Incoming::Ack {
            reference: 7,
            report: Some(&[1, 0])
        })
    );
    assert_eq!(acknowledge(9), [2, 9]);
    assert_eq!(reject(9, 41).unwrap(), [4, 9, 1, 41]);
    for wrong in [0, 2, 4, 6, 7, 9, 0x83] {
        assert_eq!(parse(&[wrong, 7]), Err(Error::Unsupported));
    }
}
#[test]
fn relay_lengths_bcd_padding_optional_tlvs_and_trailing_bytes_are_strict() {
    let v = [1, 9, 3, 0x91, 0x21, 0xf3, 0, 3, 0, 0, 0];
    assert_eq!(
        parse(&v),
        Ok(Incoming::Data {
            reference: 9,
            originator: &v[3..6],
            tpdu: &v[8..]
        })
    );
    for n in 0..v.len() {
        assert!(parse(&v[..n]).is_err());
    }
    let mut extra = v.to_vec();
    extra.push(0);
    assert!(parse(&extra).is_err());
    let mut invalid = v;
    invalid[4] = 0xf1;
    assert!(parse(&invalid).is_err());
    for bad in [
        &[3, 9, 0x41, 0][..],
        &[5, 9, 0],
        &[5, 9, 3, 1, 2, 3],
        &[3, 9, 0x42, 1, 0],
        &[1, 9, 1, 0x91, 0, 1, 0],
    ] {
        assert!(parse(bad).is_err());
    }
    assert!(ServiceCentre::new("+12;bad").is_err());
}
