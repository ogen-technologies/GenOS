use ogen_t40_port::eta6963::{Error, snapshot::Snapshot};
const RAW: [u8; 12] = [
    8, 11, 0x9e, 0x82, 0x89, 0x87, 0x63, 0x4c, 0xa4, 0, 0x80, 0x3c,
];
#[test]
fn full_snapshot_distinguishes_latched_fault_from_current_and_checks_configuration() {
    let mut o = Snapshot::new(0);
    let mut regs = Vec::new();
    let mut result = None;
    while let Some(r) = o.next(0).unwrap() {
        assert_eq!(o.next(0), Ok(None));
        let byte = if regs.len() == 10 {
            0x80
        } else {
            RAW[r as usize]
        };
        regs.push(r as u8);
        result = o.accept(Ok(byte), 0).unwrap();
    }
    let img = result.unwrap();
    assert_eq!(img.registers, RAW);
    assert_eq!(img.latched_fault, 0x80);
    assert_eq!(
        regs,
        [
            11, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 9, 10, 0, 1, 2, 3, 4, 5, 6, 7, 11
        ]
    );
}
#[test]
fn no_partial_snapshot_on_transport_change_protocol_or_expired_time() {
    for fail in 0..22 {
        let mut o = Snapshot::new(0);
        for i in 0..=fail {
            let r = o.next(0).unwrap().unwrap();
            let response = if i == fail {
                Err(Error::Transport)
            } else {
                Ok(RAW[r as usize])
            };
            if i == fail {
                assert_eq!(o.accept(response, 0), Err(Error::Transport));
            } else {
                assert_eq!(o.accept(response, 0), Ok(None));
            }
        }
        assert_eq!(o.next(0), Err(Error::Transport));
    }
    for change in 13..22 {
        let mut o = Snapshot::new(0);
        for i in 0..=change {
            let r = o.next(0).unwrap().unwrap();
            let byte = RAW[r as usize] ^ u8::from(i == change);
            let expected = if i == change {
                Err(Error::Readback)
            } else {
                Ok(None)
            };
            assert_eq!(o.accept(Ok(byte), 0), expected);
        }
    }
    let mut o = Snapshot::new(0);
    assert_eq!(o.accept(Ok(0), 0), Err(Error::Protocol));
    let mut o = Snapshot::new(0);
    assert_eq!(o.next(13_000_000), Err(Error::Deadline));
}
