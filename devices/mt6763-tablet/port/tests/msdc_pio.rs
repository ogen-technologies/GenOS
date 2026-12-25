use ogen_t40_port::msdc::{self, pio};

struct Clock(u64, bool);
impl pio::Counter for Clock {
    fn now(&mut self) -> u64 {
        if !self.1 {
            self.0 = self.0.wrapping_add(10);
        }
        self.0
    }
}
struct Bus {
    cfg: u32,
    irq_enable: u32,
    initial_irq: u32,
    initial_fifo: u32,
    dma: u32,
    blocks: u32,
    bytes: [u8; 512],
    started: bool,
    command_ack: bool,
    complete_ack: bool,
    fifo_reads: usize,
    data_words: usize,
    command_error: u32,
    data_error: u32,
    response: u32,
    missing_complete: bool,
    never_ready: bool,
    changed_cfg: bool,
    expected_command: u32,
    expected_argument: u32,
    reads: usize,
    writes: Vec<(u16, u32)>,
}
impl Default for Bus {
    fn default() -> Self {
        let mut bytes = [0; 512];
        bytes[192] = 8;
        bytes[183] = 2;
        bytes[185] = 1;
        bytes[212..216].copy_from_slice(&61_071_360u32.to_le_bytes());
        Self {
            cfg: 0x0220_0199,
            irq_enable: 0,
            initial_irq: 0,
            initial_fifo: 0,
            dma: 0x6108,
            blocks: 7,
            bytes,
            started: false,
            command_ack: false,
            complete_ack: false,
            fifo_reads: 0,
            data_words: 128,
            command_error: 0,
            data_error: 0,
            response: 0x900,
            missing_complete: false,
            never_ready: false,
            changed_cfg: false,
            expected_command: pio::EXT_CSD_COMMAND,
            expected_argument: 0,
            reads: 0,
            writes: vec![],
        }
    }
}
impl msdc::Registers for Bus {
    fn read(&mut self, offset: u16) -> Result<u32, msdc::Error> {
        self.reads += 1;
        Ok(match offset {
            0 => self.cfg ^ (u32::from(self.changed_cfg && self.complete_ack) * 0x100),
            4 => 0x10,
            8 => 0x81ff0002,
            0xc if !self.started => self.initial_irq,
            0xc if !self.command_ack => {
                if self.never_ready {
                    0
                } else if self.command_error != 0 {
                    self.command_error
                } else {
                    0x100
                }
            }
            0xc if self.data_error != 0 && self.fifo_reads >= 8 => self.data_error,
            0xc if self.fifo_reads == self.data_words && !self.complete_ack => {
                if self.missing_complete { 0 } else { 0x1000 }
            }
            0xc => 0,
            0x10 => self.irq_enable,
            0x14 if !self.started => self.initial_fifo,
            0x14 => ((self.data_words - self.fifo_reads).min(16) * 4) as u32,
            0x1c => {
                assert!(self.started && self.command_ack && self.fifo_reads < self.data_words);
                let at = self.fifo_reads * 4;
                self.fifo_reads += 1;
                u32::from_le_bytes(self.bytes[at..at + 4].try_into().unwrap())
            }
            0x30 => 0x09020000,
            0x3c => 0,
            0x40 => self.response,
            0x50 => self.blocks,
            0x98 => self.dma,
            0x110 => 0,
            0x114 => 0x20160616,
            other => panic!("unestablished read {other:x}"),
        })
    }
}
impl pio::Registers for Bus {
    fn write(&mut self, offset: u16, value: u32) -> Result<(), pio::Error> {
        match (offset, value) {
            (0x50, count) => self.blocks = count,
            (0x38, argument) => {
                assert_eq!(argument, self.expected_argument);
            }
            (0x34, command) => {
                assert_eq!(command, self.expected_command);
                assert!(!self.started);
                self.started = true;
            }
            (0xc, 0x100) => self.command_ack = true,
            (0xc, 0x1000) => self.complete_ack = true,
            other => panic!("unestablished or non-read command write {other:x?}"),
        }
        self.writes.push((offset, value));
        Ok(())
    }
}
fn read(bus: &mut Bus) -> (Result<pio::CardInfo, pio::Error>, pio::Progress) {
    let mut reader = pio::Reader::default();
    let result = reader.read_info(bus, &mut Clock(0, false), 13_000_000);
    (result, reader.progress())
}

#[test]
fn inherited_pio_read_requires_full_crc_checked_data_and_restores_block_count() {
    let mut bus = Bus::default();
    let (result, progress) = read(&mut bus);
    let info = result.unwrap();
    assert_eq!(info.sectors, 61_071_360);
    assert_eq!(
        (info.revision, info.bus_width, info.partition_access),
        (8, 2, 0)
    );
    assert_eq!(progress.transferred, 512);
    assert!(progress.configuration_restored);
    assert_eq!(bus.blocks, 7);
    assert_eq!(
        bus.writes,
        [
            (0x50, 1),
            (0x38, 0),
            (0x34, 0x02000888),
            (0xc, 0x100),
            (0xc, 0x1000),
            (0x50, 7)
        ]
    );
}

#[test]
fn invalid_inherited_state_never_starts_a_command_or_writes_a_register() {
    let cases = [
        Bus {
            cfg: 0x0220_0191,
            ..Bus::default()
        }, // DMA mode
        Bus {
            cfg: 0x0220_0119,
            ..Bus::default()
        }, // clock unstable
        Bus {
            cfg: 0x0220_019d,
            ..Bus::default()
        }, // reset in progress
        Bus {
            dma: 1,
            ..Bus::default()
        },
        Bus {
            irq_enable: 0x100,
            ..Bus::default()
        },
        Bus {
            initial_irq: 0x100,
            ..Bus::default()
        },
        Bus {
            initial_fifo: 4,
            ..Bus::default()
        },
    ];
    for mut bus in cases {
        assert!(read(&mut bus).0.is_err());
        assert!(bus.writes.is_empty());
        assert_eq!(bus.fifo_reads, 0);
    }
}

#[test]
fn command_data_response_and_truncation_failures_latch_without_retry_or_reset() {
    for (mut bus, expected) in [
        (
            Bus {
                command_error: 0x200,
                ..Bus::default()
            },
            pio::Error::CommandTimeout,
        ),
        (
            Bus {
                command_error: 0x400,
                ..Bus::default()
            },
            pio::Error::CommandCrc,
        ),
        (
            Bus {
                response: 0x400900,
                ..Bus::default()
            },
            pio::Error::Response,
        ),
        (
            Bus {
                response: 0,
                ..Bus::default()
            },
            pio::Error::Response,
        ),
        (
            Bus {
                data_error: 0x4000,
                ..Bus::default()
            },
            pio::Error::DataTimeout,
        ),
        (
            Bus {
                data_error: 0x8000,
                ..Bus::default()
            },
            pio::Error::DataCrc,
        ),
        (
            Bus {
                data_error: 0x10000,
                ..Bus::default()
            },
            pio::Error::HostChanged,
        ),
        (
            Bus {
                data_words: 64,
                ..Bus::default()
            },
            pio::Error::Fifo,
        ),
        (
            Bus {
                changed_cfg: true,
                ..Bus::default()
            },
            pio::Error::HostChanged,
        ),
    ] {
        let mut reader = pio::Reader::default();
        assert_eq!(
            reader.read_info(&mut bus, &mut Clock(0, false), 13_000_000),
            Err(expected)
        );
        let writes = bus.writes.len();
        assert_eq!(
            reader.read_info(&mut bus, &mut Clock(0, false), 13_000_000),
            Err(pio::Error::Failed)
        );
        assert_eq!(bus.writes.len(), writes);
        assert!(!reader.progress().configuration_restored);
    }
}

#[test]
fn both_elapsed_time_and_stalled_counter_are_bounded() {
    for stalled in [false, true] {
        let mut bus = Bus {
            never_ready: true,
            ..Bus::default()
        };
        assert_eq!(
            pio::Reader::default().read_info(
                &mut bus,
                &mut Clock(u64::MAX - 100, stalled),
                1_000_000
            ),
            Err(pio::Error::Timeout)
        );
        assert_eq!(bus.fifo_reads, 0);
    }
    let mut bus = Bus {
        missing_complete: true,
        ..Bus::default()
    };
    assert_eq!(read(&mut bus).0, Err(pio::Error::Timeout));
    assert_eq!(bus.fifo_reads, 128);
}

#[test]
fn unsupported_geometry_is_reported_after_restoring_the_completed_host() {
    for index in [61, 183, 185, 192, 212] {
        let mut bus = Bus::default();
        if index == 212 {
            bus.bytes[212..216].fill(0);
        } else {
            bus.bytes[index] = 255;
        }
        let (result, progress) = read(&mut bus);
        assert_eq!(result, Err(pio::Error::Geometry));
        assert!(progress.configuration_restored);
    }
    let mut bytes = Bus::default().bytes;
    bytes[179] = 0xf9;
    assert_eq!(pio::CardInfo::decode(&bytes).unwrap().partition_access, 1);
    // A decoded geometry is not authorization to read a user partition.
}

#[test]
fn factory_observer_gets_complete_configuration_before_semantic_validation_only() {
    let mut bus = Bus::default();
    bus.bytes[183] = 0; // Observed on this card despite an eight-bit host bus.
    let expected = bus.bytes;
    let mut captured = Vec::new();
    let result = pio::Reader::default().read_info_observed(
        &mut bus,
        &mut Clock(0, false),
        13_000_000,
        |bytes| captured.extend_from_slice(bytes),
    );
    assert_eq!(result.unwrap().bus_width, 0);
    assert_eq!(captured, expected);

    let mut bus = Bus::default();
    bus.bytes[192] = 255;
    let mut captured = Vec::new();
    assert_eq!(
        pio::Reader::default().read_info_observed(
            &mut bus,
            &mut Clock(0, false),
            13_000_000,
            |bytes| captured.extend_from_slice(bytes)
        ),
        Err(pio::Error::Geometry)
    );
    assert_eq!(captured[192], 255);
    for mut bus in [
        Bus {
            data_error: 0x8000,
            ..Bus::default()
        },
        Bus {
            data_words: 64,
            ..Bus::default()
        },
        Bus {
            changed_cfg: true,
            ..Bus::default()
        },
    ] {
        let mut called = false;
        assert!(
            pio::Reader::default()
                .read_info_observed(&mut bus, &mut Clock(0, false), 13_000_000, |_| called =
                    true)
                .is_err()
        );
        assert!(!called);
    }
}

#[test]
fn sector_reads_require_reader_owned_initialization_and_check_bounds_before_io() {
    let mut reader = pio::Reader::default();
    let mut output = [0xa5; 512];
    let mut bus = Bus::default();
    assert_eq!(
        reader.read_sector(&mut bus, &mut Clock(0, false), 13_000_000, 0, &mut output),
        Err(pio::Error::Unsupported)
    );
    assert_eq!(bus.reads, 0);
    assert_eq!(output, [0; 512]);
    let info = reader
        .read_info(&mut bus, &mut Clock(0, false), 13_000_000)
        .unwrap();
    for sector in [u64::from(info.sectors), u64::MAX] {
        let mut bus = Bus::default();
        output.fill(0xa5);
        assert_eq!(
            reader.read_sector(
                &mut bus,
                &mut Clock(0, false),
                13_000_000,
                sector,
                &mut output
            ),
            Err(pio::Error::Bounds)
        );
        assert_eq!(bus.reads, 0);
        assert!(bus.writes.is_empty());
        assert_eq!(output, [0; 512]);
    }
    let mut bus = Bus {
        expected_command: pio::READ_SINGLE_BLOCK,
        expected_argument: 1,
        ..Bus::default()
    };
    let expected = bus.bytes;
    reader
        .read_sector(&mut bus, &mut Clock(0, false), 13_000_000, 1, &mut output)
        .unwrap();
    assert_eq!(output, expected);
    assert_eq!(
        &bus.writes[..3],
        &[(0x50, 1), (0x38, 1), (0x34, 0x02000891)]
    );
    assert!(reader.progress().configuration_restored);
}

#[test]
fn foreign_partitions_unsupported_sector_sizes_and_failed_transfers_cannot_leak_a_read() {
    for (index, value) in [(179, 1), (61, 1)] {
        let mut reader = pio::Reader::default();
        let mut init = Bus::default();
        init.bytes[index] = value;
        reader
            .read_info(&mut init, &mut Clock(0, false), 13_000_000)
            .unwrap();
        let mut bus = Bus::default();
        let mut output = [0xa5; 512];
        assert_eq!(
            reader.read_sector(&mut bus, &mut Clock(0, false), 13_000_000, 0, &mut output),
            Err(pio::Error::Unsupported)
        );
        assert_eq!(bus.reads, 0);
        assert_eq!(output, [0; 512]);
    }
    let mut reader = pio::Reader::default();
    reader
        .read_info(&mut Bus::default(), &mut Clock(0, false), 13_000_000)
        .unwrap();
    let mut bus = Bus {
        bytes: [0x5a; 512],
        expected_command: pio::READ_SINGLE_BLOCK,
        data_error: 0x8000,
        ..Bus::default()
    };
    let mut output = [0xa5; 512];
    assert_eq!(
        reader.read_sector(&mut bus, &mut Clock(0, false), 13_000_000, 0, &mut output),
        Err(pio::Error::DataCrc)
    );
    assert!(bus.fifo_reads > 0);
    assert_eq!(output, [0; 512]);
    let count = bus.reads;
    assert_eq!(
        reader.read_sector(&mut bus, &mut Clock(0, false), 13_000_000, 0, &mut output),
        Err(pio::Error::Failed)
    );
    assert_eq!(bus.reads, count);
}
