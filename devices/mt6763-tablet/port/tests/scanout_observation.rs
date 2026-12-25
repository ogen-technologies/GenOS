use ogen_t40_port::scanout::observation::{Error, Observation, READS, Register, Registers, WORDS};

const OFFSETS: [u16; 27] = [
    4, 8, 12, 0x20, 0x24, 0x2c, 0x240, 0x30, 0x38, 0x3c, 0x44, 0xf40, 0x50, 0x58, 0x5c, 0x64,
    0xf60, 0x70, 0x78, 0x7c, 0x84, 0xf80, 0x90, 0x98, 0x9c, 0xa4, 0xfa0,
];
struct Bus {
    reads: Vec<u16>,
    changed: Option<usize>,
    fail: Option<usize>,
}
impl Registers for Bus {
    fn read(&mut self, register: Register) -> Result<u32, Error> {
        let index = self.reads.len();
        assert!(index < READS);
        assert_eq!(register.offset(), OFFSETS[index % OFFSETS.len()]);
        self.reads.push(register.offset());
        if self.fail == Some(index) {
            return Err(Error::Transport);
        }
        Ok(0xf0000000
            | u32::from(register.offset())
            | if self.changed == Some(index) {
                1 << 20
            } else {
                0
            })
    }
}
fn bus() -> Bus {
    Bus {
        reads: Vec::new(),
        changed: None,
        fail: None,
    }
}
#[test]
fn bounded_read_only_capture_preserves_every_field_and_padding() {
    let mut b = bus();
    let result = Observation::capture(&mut b).unwrap();
    assert_eq!(b.reads.len(), READS);
    assert!(result.repeat_equal());
    assert_eq!(result.words()[WORDS - 1], 0);
    let mut decoded = Vec::new();
    for (a, b) in result.encoded() {
        decoded.extend([a as u32, (a >> 32) as u32, b as u32, (b >> 32) as u32]);
    }
    assert_eq!(decoded, result.words());
    for (index, offset) in OFFSETS.into_iter().enumerate() {
        assert_eq!(decoded[index], 0xf0000000 | u32::from(offset));
    }
}
#[test]
fn changes_in_each_configuration_field_are_reported_without_retry() {
    for index in 0..OFFSETS.len() {
        let mut b = bus();
        b.changed = Some(OFFSETS.len() + index);
        let result = Observation::capture(&mut b).unwrap();
        assert_eq!(
            result.repeat_equal(),
            matches!(index, 1 | 6),
            "field {index}"
        );
        assert_eq!(b.reads.len(), READS);
        let mut different = bus();
        different.changed = Some(index);
        let other = Observation::capture(&mut different).unwrap();
        assert_eq!(result.same_configuration(&other), matches!(index, 1 | 6));
    }
}
#[test]
fn a_failed_read_terminates_at_that_field_without_retries_or_partial_success() {
    for index in 0..READS {
        let mut b = bus();
        b.fail = Some(index);
        assert!(matches!(
            Observation::capture(&mut b),
            Err(Error::Transport)
        ));
        assert_eq!(b.reads.len(), index + 1);
    }
}
