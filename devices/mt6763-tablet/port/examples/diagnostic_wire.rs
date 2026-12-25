//! Host-only acceptance fixture: exercise the real full trace ring and EP0
//! encoder together. No USB controller, physical memory or board I/O is used.
use ogen_lab_protocol::{Action, Device, INFO_REQUEST, MAX_CHUNK, PACKET, REPORT_REQUEST, Setup};
use ogen_t40_port::diagnostic::{CAPACITY, CONSOLE_BYTES, Log};
use std::io::{self, Write};

fn transfer(device: &mut Device<'_>, output: &mut impl Write, request: u8, offset: u16, size: u16) {
    assert_eq!(
        device.setup(Setup {
            kind: 0xc0,
            request,
            value: offset,
            index: 0,
            length: size,
        }),
        Action::Data
    );
    let mut packet = [0; PACKET];
    let mut sent = 0;
    while let Some((length, _last)) = device.packet(&mut packet) {
        output.write_all(&packet[..length]).unwrap();
        sent += length;
    }
    assert_eq!(sent, usize::from(size));
    device.status_complete();
}

fn main() {
    let session = [0x42; 16];
    let mut log = Log::new();
    log.record(
        1,
        u64::from_le_bytes([0x42; 8]),
        u64::from_le_bytes([0x42; 8]),
    );
    for i in 1..CAPACITY {
        log.record(0x400 + i as u32, i as u64, !(i as u64));
    }
    let console = log.encode();
    assert_eq!(console.bytes().len(), CONSOLE_BYTES);
    let mut device = Device::new(console.bytes(), session).unwrap();
    for request in [5, 9] {
        assert_eq!(
            device.setup(Setup {
                kind: 0,
                request,
                value: 1,
                index: 0,
                length: 0,
            }),
            Action::Status
        );
        device.status_complete();
    }
    let mut output = io::stdout().lock();
    transfer(&mut device, &mut output, INFO_REQUEST, 0, 32);
    for offset in (0..CONSOLE_BYTES).step_by(MAX_CHUNK) {
        let length = MAX_CHUNK.min(CONSOLE_BYTES - offset);
        transfer(
            &mut device,
            &mut output,
            REPORT_REQUEST,
            offset as u16,
            length as u16,
        );
    }
}
