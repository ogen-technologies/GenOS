use ogen_t40_port::touch::{self, Error, Frame, Registers};

struct Bus {
    reads: Vec<(u8, Vec<u8>)>,
    cursor: usize,
    fail: Option<usize>,
}
impl Registers for Bus {
    fn read(&mut self, register: u8, output: &mut [u8]) -> Result<(), Error> {
        let index = self.cursor;
        self.cursor += 1;
        if self.fail == Some(index) {
            return Err(Error::Transport);
        }
        let (expected, bytes) = &self.reads[index];
        assert_eq!(register, *expected);
        assert_eq!(output.len(), bytes.len());
        output.copy_from_slice(bytes);
        Ok(())
    }
}
fn bus(reads: Vec<(u8, Vec<u8>)>) -> Bus {
    Bus {
        reads,
        cursor: 0,
        fail: None,
    }
}

#[test]
fn packet_bounds_and_raw_coordinates_preserve_the_proven_wire_format() {
    for count in 0..=10 {
        let mut packet = vec![0; 4 + count * 4];
        packet[0] = count as u8;
        for (i, contact) in packet[4..].chunks_exact_mut(4).enumerate() {
            contact.copy_from_slice(&[0x21, 0x43, 0x65, ((i as u8) << 4) | 7]);
        }
        let frame = Frame::decode(&packet).unwrap();
        assert_eq!(frame.contacts().len(), count);
        for (i, contact) in frame.contacts().iter().enumerate() {
            assert_eq!(
                (contact.x, contact.y, contact.id_hint),
                (0x765, 0x4321, i as u8)
            );
        }
        if count > 0 {
            assert!(Frame::decode(&packet[..packet.len() - 1]).is_err());
        }
    }
    for invalid in [vec![], vec![0; 3], vec![11; 44], vec![0; 45]] {
        assert!(matches!(Frame::decode(&invalid), Err(Error::Malformed)));
    }
}

#[test]
fn invalid_sensor_flags_are_rejected_instead_of_masked_into_false_touches() {
    for (high, expected) in [
        (0, Some((17, 42))),
        (0x80, Some((17, 42))),
        (0x40, None),
        (0x10, None),
    ] {
        let frame = Frame::decode(&[1, 0, 0, 0, 42, high, 17, 0]).unwrap();
        assert_eq!(frame.contacts()[0].sensor_coordinates(), expected);
    }
}

#[test]
fn pair_reads_are_bounded_and_changes_or_partial_transfers_never_emit_contacts() {
    let header = vec![3, 0, 0x12, 0x34];
    let records = vec![
        (0x80, header.clone()),
        (0x84, vec![1, 0, 2, 0, 3, 0, 4, 0]),
        (0x8c, vec![5, 0, 6, 0, 0, 0, 0, 0]),
        (0x80, header),
    ];
    let mut valid = bus(records.clone());
    let frame = Frame::read(&mut valid).unwrap();
    assert_eq!(frame.contacts().len(), 3);
    assert_eq!((frame.contacts()[2].x, frame.contacts()[2].y), (6, 5));
    assert_eq!(valid.cursor, 4);
    for fail in 0..4 {
        let mut broken = bus(records.clone());
        broken.fail = Some(fail);
        assert!(matches!(Frame::read(&mut broken), Err(Error::Transport)));
        assert_eq!(broken.cursor, fail + 1);
    }
    let mut changed = bus(records);
    changed.reads[3].1[2] ^= 1;
    assert!(matches!(
        Frame::read(&mut changed),
        Err(Error::ChangedDuringRead)
    ));
    let mut excessive = bus(vec![(0x80, vec![11, 0, 0, 0])]);
    assert!(matches!(Frame::read(&mut excessive), Err(Error::Malformed)));
    assert_eq!(excessive.cursor, 1);
}

#[test]
fn chip_probe_requires_ready_firmware_and_does_not_reset_or_load_anything() {
    let mut valid = bus(vec![
        (0xb0, touch::READY.to_le_bytes().to_vec()),
        (0xfc, 0x12345678u32.to_le_bytes().to_vec()),
        (0xb4, 7u32.to_le_bytes().to_vec()),
    ]);
    assert_eq!(touch::probe(&mut valid).unwrap().chip_id, 0x12345678);
    let mut inactive = bus(vec![(0xb0, vec![0; 4])]);
    assert_eq!(touch::probe(&mut inactive), Err(Error::FirmwareUnavailable));
    assert_eq!(inactive.cursor, 1);
    let mut absent = bus(vec![
        (0xb0, touch::READY.to_le_bytes().to_vec()),
        (0xfc, vec![0xff; 4]),
    ]);
    assert_eq!(touch::probe(&mut absent), Err(Error::IdentityUnavailable));
}

struct Loader {
    writes: Vec<(u8, Vec<u8>)>,
    delays: Vec<u32>,
    fail_at: Option<usize>,
    reads: usize,
}
impl Registers for Loader {
    fn read(&mut self, register: u8, out: &mut [u8]) -> Result<(), Error> {
        self.reads += 1;
        assert_eq!(register, 0xb0);
        out.copy_from_slice(&touch::READY.to_le_bytes());
        Ok(())
    }
}
impl touch::BootRegisters for Loader {
    fn write(&mut self, register: u8, data: &[u8]) -> Result<(), Error> {
        self.writes.push((register, data.to_vec()));
        if self.fail_at == Some(self.writes.len() - 1) {
            Err(Error::Transport)
        } else {
            Ok(())
        }
    }
    fn delay_ms(&mut self, milliseconds: u32) -> Result<(), Error> {
        self.delays.push(milliseconds);
        Ok(())
    }
}
fn loader() -> Loader {
    Loader {
        writes: vec![],
        delays: vec![],
        fail_at: None,
        reads: 0,
    }
}

struct RegisterTestBus {
    operations: Vec<(u8, u32)>,
    fail_at: Option<usize>,
    value: u8,
    ignore_write: bool,
}
impl RegisterTestBus {
    fn step(&mut self, kind: u8, value: u32) -> Result<(), Error> {
        let index = self.operations.len();
        self.operations.push((kind, value));
        if self.fail_at == Some(index) {
            Err(Error::Transport)
        } else {
            Ok(())
        }
    }
}
impl Registers for RegisterTestBus {
    fn read(&mut self, register: u8, output: &mut [u8]) -> Result<(), Error> {
        assert_eq!(output.len(), 1);
        self.step(b'r', u32::from(register))?;
        output[0] = self.value;
        Ok(())
    }
}
impl touch::BootRegisters for RegisterTestBus {
    fn write(&mut self, register: u8, data: &[u8]) -> Result<(), Error> {
        assert_eq!((register, data), (0xf0, &[0x12][..]));
        self.step(b'w', u32::from(register))?;
        if !self.ignore_write {
            self.value = data[0];
        }
        Ok(())
    }
    fn delay_ms(&mut self, milliseconds: u32) -> Result<(), Error> {
        self.step(b'd', milliseconds)
    }
}
fn register_bus() -> RegisterTestBus {
    RegisterTestBus {
        operations: vec![],
        fail_at: None,
        value: 0,
        ignore_write: false,
    }
}
#[test]
fn register_self_test_proves_write_readback_and_bounds_each_failure_phase() {
    for (order, expected, phases) in [
        (
            touch::TestOrder::ReadWriteRead,
            vec![
                (b'r', 0xf0),
                (b'd', 2),
                (b'w', 0xf0),
                (b'd', 2),
                (b'r', 0xf0),
            ],
            vec![1, 1, 2, 2, 3],
        ),
        (
            touch::TestOrder::WriteRead,
            vec![(b'w', 0xf0), (b'd', 2), (b'r', 0xf0)],
            vec![2, 2, 3],
        ),
    ] {
        let mut bus = register_bus();
        touch::register_test(&mut bus, order).unwrap();
        assert_eq!(bus.operations, expected);
        for (index, phase) in phases.into_iter().enumerate() {
            let mut bus = register_bus();
            bus.fail_at = Some(index);
            let failure = touch::register_test(&mut bus, order).unwrap_err();
            assert_eq!(
                (failure.phase, failure.error, failure.observed),
                (phase, Error::Transport, None)
            );
            assert_eq!(bus.operations.len(), index + 1);
        }
        let mut bus = register_bus();
        bus.ignore_write = true;
        let failure = touch::register_test(&mut bus, order).unwrap_err();
        assert_eq!((failure.phase, failure.observed), (4, Some(0)));
    }
}
#[test]
fn microcode_is_fully_validated_before_any_write_and_stops_on_the_first_error() {
    let words = [0xf0u32, 2, 4, 0x12345678];
    let firmware: Vec<u8> = words.iter().flat_map(|v| v.to_le_bytes()).collect();
    let mut valid = loader();
    touch::load(&mut valid, &firmware).unwrap();
    assert_eq!(
        &valid.writes[4..9],
        &[
            (0xe0, vec![0x88]),
            (0xe4, vec![4]),
            (0xbc, vec![0; 4]),
            (0xf0, vec![0, 0, 0xfe, 1]),
            (0x78, vec![5, 0, 0, 0x80]),
        ]
    );
    assert!(valid.writes.contains(&(0xf0, 2u32.to_le_bytes().to_vec())));
    assert!(
        valid
            .writes
            .contains(&(4, 0x12345678u32.to_le_bytes().to_vec()))
    );
    assert_eq!(valid.reads, 1);
    for fail in 0..valid.writes.len() {
        let mut broken = loader();
        broken.fail_at = Some(fail);
        assert_eq!(touch::load(&mut broken, &firmware), Err(Error::Transport));
        assert_eq!(broken.writes.len(), fail + 1);
        assert_eq!(broken.reads, 0);
    }
    let mut corrupted = firmware.clone();
    corrupted[8] = 0x80;
    for data in [
        vec![],
        firmware[..15].to_vec(),
        vec![0; 4852 * 8],
        corrupted,
        vec![4; 8],
    ] {
        let mut bus = loader();
        assert_eq!(touch::load(&mut bus, &data), Err(Error::Malformed));
        assert!(bus.writes.is_empty());
        assert!(bus.delays.is_empty());
        assert_eq!(bus.reads, 0);
    }
}
