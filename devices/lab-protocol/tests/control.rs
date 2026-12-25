use ogen_lab_protocol::{Action, Device, MAX_REPORT, PACKET, Setup, crc32};

fn request(kind: u8, request: u8, value: u16, index: u16, length: u16) -> Setup {
    Setup {
        kind,
        request,
        value,
        index,
        length,
    }
}
fn configured(report: &[u8]) -> Device<'_> {
    let mut d = Device::new(report, [7; 16]).unwrap();
    assert_eq!(d.setup(request(0, 5, 9, 0, 0)), Action::Status);
    d.status_complete();
    assert_eq!(d.setup(request(0, 9, 1, 0, 0)), Action::Status);
    d.status_complete();
    d
}
fn bytes(d: &mut Device<'_>) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buf = [0; PACKET];
    for _ in 0..260 {
        match d.packet(&mut buf) {
            Some((n, last)) => {
                out.extend_from_slice(&buf[..n]);
                if last {
                    assert!(d.packet(&mut buf).is_none());
                    return out;
                }
            }
            None => return out,
        }
    }
    panic!("unbounded control transfer");
}
#[test]
fn report_integrity_is_session_bound_and_complete_without_padding_leaks() {
    assert_eq!(crc32(b"123456789"), 0xcbf43926);
    let report: Vec<_> = (0..MAX_REPORT).map(|i| (i * 17) as u8).collect();
    let mut d = configured(&report);
    assert_eq!(d.setup(request(0xc0, 0x50, 0, 0, 32)), Action::Data);
    let info = bytes(&mut d);
    assert_eq!(&info[..8], b"OGENLAB1");
    assert_eq!(&info[8..12], &(MAX_REPORT as u32).to_le_bytes());
    assert_eq!(&info[12..16], &crc32(&report).to_le_bytes());
    assert_eq!(&info[16..], &[7; 16]);
    for offset in (0..MAX_REPORT).step_by(512) {
        assert_eq!(
            d.setup(request(0xc0, 0x51, offset as u16, 0, 512)),
            Action::Data
        );
        assert_eq!(bytes(&mut d), report[offset..offset + 512]);
    }
}
#[test]
fn pending_address_and_configuration_are_cancelled_by_setup_and_reset() {
    let mut d = Device::new(b"public", [1; 16]).unwrap();
    assert_eq!(d.setup(request(0, 5, 127, 0, 0)), Action::Status);
    assert_eq!(d.address(), 0);
    d.abort();
    d.status_complete();
    assert_eq!(d.address(), 0);
    d.setup(request(0, 5, 127, 0, 0));
    d.status_complete();
    assert_eq!(d.address(), 127);
    d.setup(request(0, 9, 1, 0, 0));
    assert_eq!(d.setup(request(0xc0, 0x50, 0, 0, 32)), Action::Stall);
    d.status_complete();
    assert_eq!(d.setup(request(0xc0, 0x50, 0, 0, 32)), Action::Stall);
    d.setup(request(0, 9, 1, 0, 0));
    d.status_complete();
    d.reset();
    assert_eq!(d.address(), 0);
    assert_eq!(d.setup(request(0xc0, 0x50, 0, 0, 32)), Action::Stall);
}
#[test]
fn arbitrary_offsets_lengths_and_vendor_writes_are_rejected() {
    let mut d = configured(&[0xaa; 517]);
    for offset in 0..=u16::MAX {
        let action = d.setup(request(0xc0, 0x51, offset, 0, 512));
        assert_eq!(
            action,
            if offset <= 5 {
                Action::Data
            } else {
                Action::Stall
            }
        );
    }
    for n in [0, 513, 1024, 65535] {
        assert_eq!(d.setup(request(0xc0, 0x51, 0, 0, n)), Action::Stall);
    }
    for kind in 0..=255 {
        if kind != 0xc0 {
            assert_eq!(d.setup(request(kind, 0x51, 0, 0, 4)), Action::Stall);
        }
    }
    assert_eq!(d.setup(request(0xc0, 0x51, 0, 1, 4)), Action::Stall);
    assert_eq!(d.setup(request(0xc0, 0x50, 0, 0, 31)), Action::Stall);
}
#[test]
fn enumeration_is_bounded_and_serial_never_contains_old_buffer_bytes() {
    let mut d = configured(b"public");
    assert_eq!(d.setup(request(0x80, 6, 0x303, 0x409, 255)), Action::Data);
    let serial = bytes(&mut d);
    assert_eq!(serial.len(), 66);
    assert_eq!(
        serial[2..]
            .chunks_exact(2)
            .map(|b| b[0])
            .collect::<Vec<_>>(),
        b"07070707070707070707070707070707"
    );
    assert_eq!(d.setup(request(0x80, 6, 0x301, 0x409, 255)), Action::Data);
    assert_eq!(bytes(&mut d), [10, 3, b'O', 0, b'G', 0, b'E', 0, b'N', 0]);
    assert_eq!(d.setup(request(0x80, 6, 0x100, 0, 8)), Action::Data);
    assert_eq!(bytes(&mut d).len(), 8);
    for value in [0x101, 0x201, 0x304, 0x600, 0xf00] {
        assert_eq!(d.setup(request(0x80, 6, value, 0, 255)), Action::Stall);
    }
}
#[test]
fn no_report_without_explicit_configuration_and_no_empty_session() {
    assert!(core::mem::size_of::<Device<'static>>() <= 256);
    assert!(Device::new(&[], [1; 16]).is_none());
    assert!(Device::new(b"a", [0; 16]).is_none());
    assert!(Device::new(&[0; MAX_REPORT + 1], [1; 16]).is_none());
    let mut d = Device::new(b"a", [1; 16]).unwrap();
    assert_eq!(d.setup(request(0xc0, 0x51, 0, 0, 1)), Action::Stall);
    assert_eq!(d.setup(request(0, 9, 1, 0, 0)), Action::Stall);
    assert_eq!(d.setup(request(0, 5, 128, 0, 0)), Action::Stall);
}
