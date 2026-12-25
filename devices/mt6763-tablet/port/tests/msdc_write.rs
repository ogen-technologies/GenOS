use ogen_t40_port::msdc::{self, pio};

#[derive(Clone, Copy, PartialEq)]
enum Command {
    Idle,
    Info,
    Write,
    Status,
    Read,
}
struct Clock(u64, bool);
impl pio::Counter for Clock {
    fn now(&mut self) -> u64 {
        if !self.1 {
            self.0 = self.0.wrapping_add(1000);
        }
        self.0
    }
}
struct Bus {
    command: Command,
    ack: bool,
    data_ack: bool,
    position: usize,
    cfg: u32,
    blocks: u32,
    info: [u8; 512],
    argument: u32,
    reply: u32,
    programmed: bool,
    busy_queries: u16,
    pending_busy: u16,
    never_ready: bool,
    no_command_irq: bool,
    error_irq: u32,
    late_error: u32,
    early_complete: bool,
    foreign_fifo: bool,
    full_fifo: bool,
    host_changed: bool,
    reads: usize,
    writes: Vec<(u16, u32)>,
    sent: Vec<u32>,
    commands: Vec<u32>,
    sectors: std::collections::BTreeMap<u32, [u8; 512]>,
}
impl Default for Bus {
    fn default() -> Self {
        let mut info = [0; 512];
        info[192] = 8;
        info[185] = 1;
        info[212..216].copy_from_slice(&61_071_360u32.to_le_bytes());
        Self {
            command: Command::Idle,
            ack: false,
            data_ack: false,
            position: 0,
            cfg: 0x02200199,
            blocks: 7,
            info,
            argument: 0,
            reply: 0x900,
            programmed: false,
            busy_queries: 0,
            pending_busy: 0,
            never_ready: false,
            no_command_irq: false,
            error_irq: 0,
            late_error: 0,
            early_complete: false,
            foreign_fifo: false,
            full_fifo: false,
            host_changed: false,
            reads: 0,
            writes: vec![],
            sent: vec![],
            commands: vec![],
            sectors: Default::default(),
        }
    }
}
impl msdc::Registers for Bus {
    fn read(&mut self, offset: u16) -> Result<u32, msdc::Error> {
        self.reads += 1;
        Ok(match offset {
            0 => {
                self.cfg
                    ^ if self.host_changed && self.programmed {
                        0x100
                    } else {
                        0
                    }
            }
            4 => 0x10,
            8 => 0x81ff0002,
            0x10 | 0x3c | 0x110 => 0,
            0x30 => 0x09020000,
            0x98 => 0x6108,
            0x114 => 0x20160616,
            0xc => match self.command {
                Command::Idle => 0,
                Command::Write if self.no_command_irq => 0,
                _ if !self.ack => 0x100,
                Command::Write if self.error_irq != 0 && self.position >= 8 => self.error_irq,
                Command::Write if self.early_complete && self.position == 8 => 0x1000,
                Command::Info | Command::Read | Command::Write
                    if self.position == 128 && !self.data_ack =>
                {
                    0x1000
                }
                _ => 0,
            },
            0x14 => match self.command {
                Command::Info | Command::Read => ((128 - self.position).min(16) * 4) as u32,
                Command::Write if self.ack && self.foreign_fifo => 4,
                Command::Write if self.ack && self.full_fifo => 128 << 16,
                _ => 0,
            },
            0x1c => {
                assert!(matches!(self.command, Command::Info | Command::Read) && self.ack);
                let at = self.position * 4;
                self.position += 1;
                let bytes = if self.command == Command::Info {
                    &self.info
                } else {
                    self.sectors.get(&self.argument).expect("written sector")
                };
                u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
            }
            0x40 => self.reply,
            0x50 => self.blocks,
            other => panic!("unexpected register read {other:x}"),
        })
    }
}
impl pio::Registers for Bus {
    fn write(&mut self, offset: u16, value: u32) -> Result<(), pio::Error> {
        self.writes.push((offset, value));
        match (offset, value) {
            (0x50, count) => self.blocks = count,
            (0x38, arg) => self.argument = arg,
            (0x34, command) => {
                assert!(self.command == Command::Idle);
                self.commands.push(command);
                self.ack = false;
                self.data_ack = false;
                self.position = 0;
                self.reply = 0x900;
                self.command = match command {
                    pio::EXT_CSD_COMMAND => {
                        assert_eq!(self.argument, 0);
                        Command::Info
                    }
                    pio::WRITE_SINGLE_BLOCK => {
                        assert!((16_000_000..16_000_288).contains(&self.argument));
                        Command::Write
                    }
                    pio::READ_SINGLE_BLOCK => Command::Read,
                    pio::SEND_STATUS => {
                        assert_eq!(self.argument, 1 << 16);
                        if self.programmed {
                            self.reply |= self.late_error;
                            if self.never_ready || self.busy_queries < self.pending_busy {
                                self.reply = 0xe00;
                                self.busy_queries += 1;
                            }
                        }
                        Command::Status
                    }
                    other => panic!("unexpected card command {other:x}"),
                };
            }
            (0xc, 0x100) => {
                self.ack = true;
                if self.command == Command::Status {
                    self.command = Command::Idle;
                }
            }
            (0xc, 0x1000) => {
                self.data_ack = true;
                if self.command == Command::Write {
                    let mut bytes = [0; 512];
                    for (out, word) in bytes
                        .chunks_exact_mut(4)
                        .zip(&self.sent[self.sent.len() - 128..])
                    {
                        out.copy_from_slice(&word.to_le_bytes());
                    }
                    self.sectors.insert(self.argument, bytes);
                }
                self.programmed |= self.command == Command::Write;
                self.command = Command::Idle;
            }
            (0x18, word) => {
                assert!(self.command == Command::Write && self.ack && self.position < 128);
                self.position += 1;
                self.sent.push(word);
            }
            other => panic!("unexpected register write {other:x?}"),
        }
        Ok(())
    }
}

#[derive(Clone)]
struct Shared(std::rc::Rc<std::cell::RefCell<Bus>>);
impl msdc::Registers for Shared {
    fn read(&mut self, o: u16) -> Result<u32, msdc::Error> {
        msdc::Registers::read(&mut *self.0.borrow_mut(), o)
    }
}
impl pio::Registers for Shared {
    fn write(&mut self, o: u16, v: u32) -> Result<(), pio::Error> {
        pio::Registers::write(&mut *self.0.borrow_mut(), o, v)
    }
}
fn block(writes: u32) -> (pio::Block<Shared, Clock>, Shared) {
    let mut bus = Bus::default();
    let reader = initialized(&mut bus);
    let shared = Shared(std::rc::Rc::new(std::cell::RefCell::new(bus)));
    let lease = pio::VolumeLease::new(16_000_000, 288, 61_071_360, 1, writes).unwrap();
    (
        pio::Block::new(reader, shared.clone(), Clock(0, false), 13_000_000, lease).unwrap(),
        shared,
    )
}
#[test]
fn relative_volume_checks_whole_batches_before_io_and_never_reaches_neighbor_sectors() {
    use gen_hal::services::{BlockDevice, DeviceError};
    let (mut b, shared) = block(2);
    for (sector, length) in [(u64::MAX, 512), (288, 512), (287, 1024), (0, 513)] {
        let before = shared.0.borrow().writes.len();
        assert_eq!(
            b.write_sectors(sector, &vec![7; length]),
            Err(DeviceError::Bounds)
        );
        let mut bytes = vec![0xa5; length];
        assert_eq!(b.read_sectors(sector, &mut bytes), Err(DeviceError::Bounds));
        assert!(bytes.iter().all(|b| *b == 0));
        assert_eq!(shared.0.borrow().writes.len(), before);
    }
    b.write_sectors(0, &[7; 1024]).unwrap();
    b.flush().unwrap();
    let mut bytes = [0; 1024];
    b.read_sectors(0, &mut bytes).unwrap();
    assert_eq!(bytes, [7; 1024]);
    assert_eq!(
        shared
            .0
            .borrow()
            .sectors
            .keys()
            .copied()
            .collect::<Vec<_>>(),
        [16_000_000, 16_000_001]
    );
    assert_eq!(
        (
            b.statistics().reads,
            b.statistics().writes,
            b.statistics().flushes
        ),
        (2, 2, 1)
    );
    let before = shared.0.borrow().writes.len();
    assert_eq!(b.write_sector(2, &[8; 512]), Err(DeviceError::ReadOnly));
    assert_eq!(b.flush(), Err(DeviceError::Failed));
    assert_eq!(shared.0.borrow().writes.len(), before);
}
#[test]
fn volume_commit_barrier_rechecks_card_errors_and_latches_failures() {
    use gen_hal::services::{BlockDevice, DeviceError};
    let (mut b, shared) = block(8);
    b.write_sector(0, &[7; 512]).unwrap();
    shared.0.borrow_mut().late_error = 1 << 26;
    assert_eq!(b.flush(), Err(DeviceError::Failed));
    assert_eq!(b.statistics().flushes, 0);
    let before = shared.0.borrow().writes.len();
    let mut out = [0xa5; 512];
    assert_eq!(b.read_sector(0, &mut out), Err(DeviceError::Failed));
    assert_eq!(out, [0; 512]);
    assert_eq!(b.write_sector(1, &[8; 512]), Err(DeviceError::Failed));
    assert_eq!(shared.0.borrow().writes.len(), before);
}
#[test]
fn volume_lease_rejects_gpt_overlap_wraparound_and_uninitialized_or_cached_cards() {
    for (first, count, rca, writes) in [
        (0, 288, 1, 1),
        (32, 288, 1, 1),
        (16_000_001, 288, 1, 1),
        (16_000_000, 280, 1, 1),
        (16_000_000, u64::MAX, 1, 1),
        (61_071_040, 288, 1, 1),
        (16_000_000, 288, 0, 1),
        (16_000_000, 288, 1, 0),
    ] {
        assert!(pio::VolumeLease::new(first, count, 61_071_360, rca, writes).is_err());
    }
    for initialized_reader in [false, true] {
        let mut bus = Bus::default();
        bus.info[33] = 1;
        let reader = if initialized_reader {
            initialized(&mut bus)
        } else {
            pio::Reader::default()
        };
        let lease = pio::VolumeLease::new(16_000_000, 288, 61_071_360, 1, 1).unwrap();
        assert!(pio::Block::new(reader, bus, Clock(0, false), 13_000_000, lease).is_err());
    }
}
fn initialized(bus: &mut Bus) -> pio::Reader {
    let mut reader = pio::Reader::default();
    reader
        .read_info(bus, &mut Clock(0, false), 13_000_000)
        .unwrap();
    reader
}
fn scope() -> pio::DiagnosticWriteScope {
    pio::DiagnosticWriteScope::new(16_000_000, 61_071_360, 1).unwrap()
}

#[test]
fn write_needs_exact_scope_reader_owned_configuration_and_disabled_card_cache() {
    let mut reader = pio::Reader::default();
    let mut bus = Bus::default();
    assert_eq!(
        reader.write_sector(
            &mut bus,
            &mut Clock(0, false),
            13_000_000,
            &mut scope(),
            16_000_000,
            &[1; 512]
        ),
        Err(pio::Error::Unsupported)
    );
    assert_eq!(bus.reads, 0);
    assert!(bus.writes.is_empty());
    for (at, value) in [(33, 1), (179, 1), (61, 1)] {
        let mut bus = Bus::default();
        bus.info[at] = value;
        let mut reader = initialized(&mut bus);
        let old = bus.writes.len();
        let reads = bus.reads;
        assert_eq!(
            reader.write_sector(
                &mut bus,
                &mut Clock(0, false),
                13_000_000,
                &mut scope(),
                16_000_000,
                &[1; 512]
            ),
            Err(pio::Error::Unsupported)
        );
        assert_eq!(bus.writes.len(), old);
        assert_eq!(bus.reads, reads);
    }
    let mut bus = Bus::default();
    let mut reader = initialized(&mut bus);
    for sector in [0, 15_999_999, 16_000_002, u64::MAX] {
        let old = bus.writes.len();
        let reads = bus.reads;
        assert_eq!(
            reader.write_sector(
                &mut bus,
                &mut Clock(0, false),
                13_000_000,
                &mut scope(),
                sector,
                &[1; 512]
            ),
            Err(pio::Error::Bounds)
        );
        assert_eq!(bus.writes.len(), old);
        assert_eq!(bus.reads, reads);
    }
    for sector in [0, 33, 16_000_001, u64::MAX, u64::MAX - 7] {
        assert!(pio::DiagnosticWriteScope::new(sector, 61_071_360, 1).is_err());
    }
    assert!(pio::DiagnosticWriteScope::new(16_000_000, 61_071_360, 0).is_err());
}

#[test]
fn completion_requires_all_words_card_program_ready_and_controller_restoration() {
    let mut bus = Bus::default();
    let mut reader = initialized(&mut bus);
    bus.pending_busy = 3;
    let data = core::array::from_fn(|i| (i as u8) ^ 0xa5);
    reader
        .write_sector(
            &mut bus,
            &mut Clock(0, false),
            13_000_000,
            &mut scope(),
            16_000_000,
            &data,
        )
        .unwrap();
    assert_eq!(bus.sent.len(), 128);
    assert_eq!(
        bus.sent
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect::<Vec<_>>(),
        data
    );
    assert_eq!(
        bus.commands
            .iter()
            .filter(|c| **c == pio::WRITE_SINGLE_BLOCK)
            .count(),
        1
    );
    assert_eq!(bus.busy_queries, 3);
    assert_eq!(bus.blocks, 7);
    let progress = reader.write_progress();
    assert_eq!(
        (
            progress.phase,
            progress.transferred,
            progress.status_queries
        ),
        (6, 512, 5)
    );
    assert!(progress.issued && progress.card_ready && progress.configuration_restored);
    assert_eq!(progress.status_response, 0x900);
    assert_eq!(progress.interrupts, 0x1100);
}

#[test]
fn the_factory_lease_allows_three_writes_only_and_refuses_further_io() {
    let mut bus = Bus::default();
    let mut reader = initialized(&mut bus);
    let mut scope = scope();
    for sector in [16_000_000, 16_000_000, 16_000_001] {
        reader
            .write_sector(
                &mut bus,
                &mut Clock(0, false),
                13_000_000,
                &mut scope,
                sector,
                &[1; 512],
            )
            .unwrap();
    }
    let count = bus.writes.len();
    let reads = bus.reads;
    assert_eq!(
        reader.write_sector(
            &mut bus,
            &mut Clock(0, false),
            13_000_000,
            &mut scope,
            16_000_001,
            &[1; 512]
        ),
        Err(pio::Error::Bounds)
    );
    assert_eq!(bus.writes.len(), count);
    assert_eq!(bus.reads, reads);
}

#[test]
fn partial_fifo_errors_late_card_errors_and_host_changes_never_report_durability() {
    for condition in 0..8 {
        let mut bus = Bus::default();
        let mut reader = initialized(&mut bus);
        match condition {
            0 => bus.early_complete = true,
            1 => bus.foreign_fifo = true,
            2 => bus.error_irq = 0x4000,
            3 => bus.error_irq = 0x8000,
            4 => bus.late_error = 1 << 26,
            5 => bus.late_error = 1 << 18,
            6 => bus.late_error = 1 << 17,
            _ => bus.host_changed = true,
        }
        assert!(
            reader
                .write_sector(
                    &mut bus,
                    &mut Clock(0, false),
                    13_000_000,
                    &mut scope(),
                    16_000_000,
                    &[1; 512]
                )
                .is_err()
        );
        assert!(!reader.write_progress().configuration_restored);
        if condition == 2 || condition == 3 {
            assert_ne!(reader.write_progress().interrupts & bus.error_irq, 0);
        }
        let reads = bus.reads;
        let writes = bus.writes.len();
        let mut bytes = [0xa5; 512];
        assert_eq!(
            reader.read_sector(&mut bus, &mut Clock(0, false), 13_000_000, 0, &mut bytes),
            Err(pio::Error::Failed)
        );
        assert_eq!(bytes, [0; 512]);
        assert_eq!(bus.reads, reads);
        assert_eq!(bus.writes.len(), writes);
        assert_eq!(
            reader.write_sector(
                &mut bus,
                &mut Clock(0, false),
                13_000_000,
                &mut scope(),
                16_000_000,
                &[1; 512]
            ),
            Err(pio::Error::Failed)
        );
        assert_eq!(bus.writes.len(), writes);
    }
}

#[test]
fn stuck_command_fifo_and_programming_have_both_time_and_iteration_limits() {
    for frozen in [false, true] {
        for condition in 0..3 {
            let mut bus = Bus::default();
            let mut reader = initialized(&mut bus);
            match condition {
                0 => bus.no_command_irq = true,
                1 => bus.full_fifo = true,
                _ => bus.never_ready = true,
            }
            assert_eq!(
                reader.write_sector(
                    &mut bus,
                    &mut Clock(u64::MAX - 1000, frozen),
                    1_000_000,
                    &mut scope(),
                    16_000_000,
                    &[1; 512]
                ),
                Err(pio::Error::Timeout)
            );
            assert!(!reader.write_progress().configuration_restored);
            assert!(
                bus.commands
                    .iter()
                    .filter(|c| **c == pio::WRITE_SINGLE_BLOCK)
                    .count()
                    <= 1
            );
        }
    }
}

#[test]
fn installer_prefix_commits_anchor_last_once_and_never_writes_outside_prefix() {
    let mut bus = Bus::default();
    let mut reader = initialized(&mut bus);
    let mut scope = pio::ProvisioningScope::new(16_000_000, 61_071_360, 1).unwrap();
    let mut order = vec![];
    while let Some(relative) = scope.next_sector() {
        let before = bus.writes.len();
        assert_eq!(
            reader.provision_sector(
                &mut bus,
                &mut Clock(0, false),
                13_000_000,
                &mut scope,
                264,
                &[0; 512]
            ),
            Err(pio::Error::Bounds)
        );
        assert_eq!(bus.writes.len(), before);
        reader
            .provision_sector(
                &mut bus,
                &mut Clock(0, false),
                13_000_000,
                &mut scope,
                relative,
                &[relative as u8; 512],
            )
            .unwrap();
        assert!(reader.write_progress().card_ready);
        assert!(reader.write_progress().configuration_restored);
        order.push(relative);
    }
    assert_eq!(order.len(), 264);
    assert_eq!(&order[..256], &(8..264).collect::<Vec<_>>());
    assert_eq!(&order[256..], &[1, 2, 3, 4, 5, 6, 7, 0]);
    assert_eq!(bus.sectors.len(), 264);
    assert!(
        bus.sectors
            .keys()
            .all(|s| (16_000_000..16_000_264).contains(s))
    );
    let before = bus.writes.len();
    assert_eq!(
        reader.provision_sector(
            &mut bus,
            &mut Clock(0, false),
            13_000_000,
            &mut scope,
            0,
            &[0; 512]
        ),
        Err(pio::Error::Bounds)
    );
    assert_eq!(bus.writes.len(), before);
}

#[test]
fn installer_uncertain_write_poisoning_prevents_anchor_commit_and_retry() {
    let mut bus = Bus::default();
    let mut reader = initialized(&mut bus);
    let mut scope = pio::ProvisioningScope::new(16_000_000, 61_071_360, 1).unwrap();
    bus.late_error = 1 << 26;
    assert!(
        reader
            .provision_sector(
                &mut bus,
                &mut Clock(0, false),
                13_000_000,
                &mut scope,
                8,
                &[0; 512]
            )
            .is_err()
    );
    let before = bus.writes.len();
    for index in [8, 9, 0] {
        assert_eq!(
            reader.provision_sector(
                &mut bus,
                &mut Clock(0, false),
                13_000_000,
                &mut scope,
                index,
                &[0; 512]
            ),
            Err(pio::Error::Failed)
        );
    }
    assert_eq!(bus.writes.len(), before);
    assert!(!bus.sectors.contains_key(&16_000_000));
}

#[test]
fn installer_scope_rejects_geometry_overflow_reserved_sectors_and_zero_rca() {
    for (first, capacity, rca) in [
        (0, 61_071_360, 1),
        (32, 61_071_360, 1),
        (16_000_001, 61_071_360, 1),
        (u64::MAX - 7, 61_071_360, 1),
        (61_071_064, 61_071_360, 1),
        (16_000_000, 61_071_360, 0),
    ] {
        assert!(pio::ProvisioningScope::new(first, capacity, rca).is_err());
    }
}
