use ogen_t40_port::pwrap::{self, Counter, Error, Field, Reader, Registers};
use std::collections::VecDeque;
const IDLE: u32 = 1 << 21;
const VALID: u32 = IDLE | (6 << 16);

#[derive(Default)]
struct Bus {
    states: VecDeque<u32>,
    writes: Vec<(u16, u32)>,
    reads: usize,
    fallback: Option<u32>,
}
impl Registers for Bus {
    fn read(&mut self, offset: u16) -> Result<u32, Error> {
        assert_eq!(offset, pwrap::STATUS);
        self.reads += 1;
        self.states
            .pop_front()
            .or(self.fallback)
            .ok_or(Error::Transport)
    }
    fn write(&mut self, offset: u16, value: u32) -> Result<(), Error> {
        self.writes.push((offset, value));
        Ok(())
    }
}
struct Clock(u64);
impl Counter for Clock {
    fn now(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(1000);
        self.0
    }
}

#[test]
fn only_four_read_commands_are_possible_and_valid_data_is_acknowledged() {
    let mut reader = Reader::default();
    let mut bus = Bus::default();
    for (field, address) in [
        (Field::ChipId, 8),
        (Field::TouchEnable, 0x1060),
        (Field::TouchActual, 0x1070),
        (Field::TouchVoltage, 0x126e),
    ] {
        bus.states.extend([IDLE, VALID | 0x5630, IDLE]);
        bus.writes.clear();
        assert_eq!(
            reader.read(&mut bus, &mut Clock(0), 13_000_000, field),
            Ok(0x5630)
        );
        assert_eq!(
            bus.writes,
            [
                (pwrap::COMMAND, (address >> 1) << 16),
                (pwrap::CLEAR_VALID, 1)
            ]
        );
        assert!(
            bus.writes
                .iter()
                .all(|(reg, value)| *reg != pwrap::COMMAND || value & (1 << 31) == 0)
        );
    }
}

#[test]
fn stale_valid_is_cleared_once_before_starting_the_read() {
    let mut bus = Bus {
        states: [VALID | 9, IDLE, VALID | 1, IDLE].into(),
        ..Bus::default()
    };
    assert_eq!(
        Reader::default().read(&mut bus, &mut Clock(0), 13_000_000, Field::TouchEnable),
        Ok(1)
    );
    assert_eq!(
        bus.writes,
        [
            (pwrap::CLEAR_VALID, 1),
            (pwrap::COMMAND, 0x08300000),
            (pwrap::CLEAR_VALID, 1)
        ]
    );
}

#[test]
fn uninitialized_busy_and_timeout_latch_without_more_register_access() {
    for (state, error) in [
        (0, Error::Unavailable),
        (u32::MAX, Error::Unavailable),
        (IDLE | (7 << 16), Error::Busy),
        (IDLE | (4 << 16), Error::Timeout),
    ] {
        let mut reader = Reader::default();
        let mut bus = Bus {
            fallback: Some(state),
            ..Bus::default()
        };
        assert_eq!(
            reader.read(
                &mut bus,
                &mut Clock(u64::MAX - 1000),
                13_000_000,
                Field::ChipId
            ),
            Err(error)
        );
        assert!(bus.writes.is_empty());
        let count = bus.reads;
        assert_eq!(
            reader.read(&mut bus, &mut Clock(0), 13_000_000, Field::ChipId),
            Err(Error::Failed)
        );
        assert_eq!(bus.reads, count);
    }
}

#[test]
fn incomplete_response_is_not_data_and_invalid_clock_does_not_access_mmio() {
    let mut reader = Reader::default();
    let mut bus = Bus {
        fallback: Some(IDLE),
        ..Bus::default()
    };
    assert_eq!(
        reader.read(&mut bus, &mut Clock(0), 0, Field::ChipId),
        Err(Error::Invalid)
    );
    assert_eq!(bus.reads, 0);
    assert_eq!(
        reader.read(&mut bus, &mut Clock(0), 13_000_000, Field::ChipId),
        Err(Error::Timeout)
    );
    assert_eq!(bus.writes, [(pwrap::COMMAND, 0x00040000)]);
}
