use ogen_t40_port::{
    gpu::power::{self, Access, Domain, Error, Register, Registers, Sequence},
    pwrap::{self, GpuRail},
};
use std::collections::BTreeMap;

#[test]
fn reset_control_requires_exact_identity_and_is_consumed_even_after_failure() {
    use ogen_t40_port::gpu::control;
    #[derive(Default)]
    struct Unavailable {
        reads: usize,
    }
    impl control::Registers for Unavailable {
        fn read(&mut self, _: control::Register) -> Result<u32, control::Error> {
            self.reads += 1;
            Err(control::Error::Transport)
        }
        fn write(&mut self, _: control::Register, _: u32) -> Result<(), control::Error> {
            panic!("no write before capability reads")
        }
    }
    for id in [0x60000001, 0x60a00002] {
        let mut bus = Bus::default();
        bus.values.insert(0x13040000, id);
        let mut clock = Clock::default();
        let mut rail = GpuRail::new();
        let mut pmic = Pmic::default();
        rail.enable(&mut pmic, &mut clock, 13_000_000).unwrap();
        let mut access = Access::new();
        access
            .identify(&mut bus, &mut clock, 13_000_000, &rail)
            .unwrap();
        let mut control = Unavailable::default();
        let result = access.reset_probe(&mut control, &mut clock, 13_000_000);
        assert_eq!(
            result.error,
            Some(if id == 0x60a00002 {
                control::Error::Transport
            } else {
                control::Error::Precondition
            })
        );
        assert_eq!(control.reads, usize::from(id == 0x60a00002));
        assert_eq!(
            access
                .reset_probe(&mut control, &mut clock, 13_000_000)
                .error,
            Some(control::Error::Precondition)
        );
        let closed = access.close(&mut bus, &mut clock, 13_000_000).unwrap();
        rail.restore(&mut pmic, &mut clock, 13_000_000, &closed)
            .unwrap();
        assert_eq!(
            access
                .reset_probe(&mut control, &mut clock, 13_000_000)
                .error,
            Some(control::Error::Precondition)
        );
        assert_eq!(control.reads, usize::from(id == 0x60a00002));
    }
}

struct Clock {
    ticks: u64,
    frozen: bool,
}
impl power::Counter for Clock {
    fn now(&mut self) -> u64 {
        if !self.frozen {
            self.ticks = self.ticks.wrapping_add(13_000);
        }
        self.ticks
    }
}
impl pwrap::Counter for Clock {
    fn now(&mut self) -> u64 {
        power::Counter::now(self)
    }
}
impl Default for Clock {
    fn default() -> Self {
        Self {
            ticks: u64::MAX - 13000,
            frozen: false,
        }
    }
}

struct Bus {
    values: BTreeMap<usize, u32>,
    writes: Vec<(usize, u32)>,
    fail_at: usize,
    gpu_reads: usize,
    ack: bool,
    gate_ack: bool,
    stuck_secondary_status: Option<u32>,
}
impl Default for Bus {
    fn default() -> Self {
        Self {
            values: [
                (0x10006180, 0x3240634c),
                (0x10006184, 0x3240634c),
                (0x10006334, 0xf12),
                (0x10006338, 0x3f3f12),
                (0x1000633c, 0x72),
                (0x10006340, 0x72),
                (0x10001228, 0xfe1f9098),
                (0x10001258, 0xf9dcc840),
                (0x10001200, 0x050000f0),
                (0x1020e000, 0),
                (0x100063d0, 1),
                (0x13000000, 0x400),
                (0x130000b0, 0x12340001),
                (0x13000010, 0x40000008),
                (0x13000180, 0xabcd0055),
                (0x13000188, 4),
                (0x13040000, 0x60000001),
            ]
            .into(),
            writes: vec![],
            fail_at: 0,
            gpu_reads: 0,
            ack: true,
            gate_ack: true,
            stuck_secondary_status: None,
        }
    }
}
impl Registers for Bus {
    fn read(&mut self, r: Register) -> Result<u32, Error> {
        if r == Register::StatusSecond
            && let Some(value) = self.stuck_secondary_status
        {
            return Ok(value);
        }
        let address = r.address();
        if address >= 0x13040000 {
            self.gpu_reads += 1;
            assert_eq!(self.values[&0x10006180] & 0xc0800010, 0xc0800010);
            assert_eq!(self.values[&0x13000000] & 0x400, 0);
        }
        Ok(*self.values.get(&address).unwrap_or(&0))
    }
    fn write(&mut self, r: Register, v: u32) -> Result<(), Error> {
        assert!(r.writable());
        let a = r.address();
        self.writes.push((a, v));
        if self.writes.len() == self.fail_at {
            self.fail_at = 0;
            return Err(Error::Transport);
        }
        match r {
            Register::Control(d) => {
                let mut actual = v;
                if self.ack {
                    for status in [0x10006180, 0x10006184] {
                        self.values.entry(status).and_modify(|s| {
                            *s = (*s & !d.bit()) | if v & 12 == 12 { d.bit() } else { 0 }
                        });
                    }
                    actual = match d {
                        Domain::Mfg => (v & !0x30000) | ((v & 0x300) << 8),
                        Domain::Core0 | Domain::Core1 => (v & !0x40) | ((v & 0x20) << 1),
                        _ => v,
                    };
                }
                self.values.insert(a, actual);
            }
            Register::BusSet
            | Register::BusSetSecond
            | Register::BusClear
            | Register::BusClearSecond => {
                let s = if matches!(r, Register::BusSet | Register::BusClear) {
                    0x10001228
                } else {
                    0x10001258
                };
                self.values.entry(s).and_modify(|x| {
                    if matches!(r, Register::BusSet | Register::BusSetSecond) {
                        *x |= v
                    } else {
                        *x &= !v
                    }
                });
            }
            Register::GateSet => {
                assert_eq!(self.values[&0x130000b0] & 1, 0);
                assert_ne!(self.values[&0x13000010] & (1 << 17), 0);
                assert_eq!(self.values[&0x13000180] & 0xff, 3);
                assert_ne!(self.values[&0x13000188] & 4, 0);
                if self.gate_ack {
                    self.values.insert(0x13000000, 0x400);
                }
            }
            Register::GateClear => {
                self.values.insert(0x13000000, 0);
            }
            _ => {
                self.values.insert(a, v);
            }
        }
        Ok(())
    }
}

struct Pmic {
    words: BTreeMap<u32, u16>,
    response: Option<u16>,
    mutations: Vec<(u32, u16)>,
}
impl Default for Pmic {
    fn default() -> Self {
        Self {
            words: [
                (8, 0x5640),
                (0x1146, 0),
                (0x1162, 0),
                (0x118a, 64),
                (0x1160, 0x4060),
                (0xb86, 1),
                (0xba2, 0x43),
                (0xba0, 0x2830),
                (0xba8, 48),
            ]
            .into(),
            response: None,
            mutations: vec![],
        }
    }
}
impl pwrap::Registers for Pmic {
    fn read(&mut self, r: u16) -> Result<u32, pwrap::Error> {
        assert_eq!(r, pwrap::STATUS);
        Ok((1 << 21) | self.response.map_or(0, |v| (6 << 16) | u32::from(v)))
    }
    fn write(&mut self, r: u16, v: u32) -> Result<(), pwrap::Error> {
        if r == pwrap::CLEAR_VALID {
            assert_eq!(v, 1);
            self.response = None;
            return Ok(());
        }
        assert_eq!(r, pwrap::COMMAND);
        let a = ((v >> 16) & 0x7fff) << 1;
        if v >> 31 == 0 {
            self.response = Some(*self.words.get(&a).expect("typed rail address"));
        } else {
            assert_eq!(a, 0x1146);
            assert!(v as u16 <= 1);
            self.mutations.push((a, v as u16));
            self.words.insert(a, v as u16);
            self.words.insert(0x1162, if v & 1 == 1 { 3 } else { 0 });
        }
        Ok(())
    }
}

#[test]
fn domain_sequence_matches_all_exact_original_cpu_write_traces() {
    let mut bus = Bus::default();
    let mut clock = Clock::default();
    let sequence = Sequence::new(13_000_000).unwrap();
    for (d, on) in Domain::ALL
        .into_iter()
        .map(|d| (d, true))
        .chain(Domain::ALL.into_iter().rev().map(|d| (d, false)))
    {
        sequence.domain(&mut bus, &mut clock, d, on).unwrap();
    }
    let expected: Vec<(usize, u32)> = include_str!("../../reference/gpu-power-trace.txt")
        .lines()
        .map(|line| {
            let mut s = line.split(',');
            s.next();
            s.next();
            (
                usize::from_str_radix(s.next().unwrap(), 16).unwrap(),
                u32::from_str_radix(s.next().unwrap(), 16).unwrap(),
            )
        })
        .collect();
    assert_eq!(bus.writes, expected);
}

#[test]
fn no_identity_access_without_a_verified_rail_and_voltage_is_never_written() {
    let mut bus = Bus::default();
    let mut c = Clock::default();
    let mut access = Access::new();
    let mut rail = GpuRail::new();
    assert_eq!(
        access.identify(&mut bus, &mut c, 13_000_000, &rail),
        Err(Error::Precondition)
    );
    assert!(bus.writes.is_empty());
    assert_eq!(bus.gpu_reads, 0);
    let mut pmic = Pmic::default();
    rail.enable(&mut pmic, &mut c, 13_000_000).unwrap();
    assert_eq!(
        access
            .identify(&mut bus, &mut c, 13_000_000, &rail)
            .unwrap()[0],
        0x60000001
    );
    let closed = access.close(&mut bus, &mut c, 13_000_000).unwrap();
    rail.restore(&mut pmic, &mut c, 13_000_000, &closed)
        .unwrap();
    assert!(!rail.changed());
    assert!(!rail.ready());
    assert_eq!(pmic.mutations, [(0x1146, 1), (0x1146, 0)]);
    assert_eq!(bus.gpu_reads, 9);
}

#[test]
fn every_interrupted_activation_write_has_a_bounded_close_and_no_early_gpu_read() {
    for fail_at in 1..=29 {
        let mut bus = Bus {
            fail_at,
            ..Bus::default()
        };
        let mut c = Clock::default();
        let mut p = Pmic::default();
        let mut rail = GpuRail::new();
        rail.enable(&mut p, &mut c, 13_000_000).unwrap();
        let mut access = Access::new();
        assert_eq!(
            access.identify(&mut bus, &mut c, 13_000_000, &rail),
            Err(Error::Transport),
            "write {fail_at}"
        );
        assert_eq!(bus.gpu_reads, 0);
        let closed = access.close(&mut bus, &mut c, 13_000_000).unwrap();
        rail.restore(&mut p, &mut c, 13_000_000, &closed).unwrap();
        assert_eq!(bus.values[&0x10006180] & 0xc0800010, 0);
    }
}

#[test]
fn wrong_rail_point_never_mutates_and_lost_ack_cannot_spin_forever() {
    for address in [8, 0x1146, 0x118a, 0x1160, 0xb86, 0xba2, 0xba0, 0xba8] {
        let mut p = Pmic::default();
        *p.words.get_mut(&address).unwrap() ^= if address == 0x1160 { 0x100 } else { 1 };
        assert!(
            GpuRail::new()
                .enable(&mut p, &mut Clock::default(), 13_000_000)
                .is_err()
        );
        assert!(p.mutations.is_empty());
    }
    for frozen in [false, true] {
        let mut bus = Bus {
            ack: false,
            ..Bus::default()
        };
        let mut c = Clock {
            frozen,
            ..Clock::default()
        };
        assert_eq!(
            Sequence::new(13_000_000)
                .unwrap()
                .domain(&mut bus, &mut c, Domain::Async, true),
            Err(Error::Timeout)
        );
        assert_eq!(bus.writes.len(), 2);
        assert_eq!(bus.gpu_reads, 0);
    }
}

#[test]
fn failed_domain_close_never_authorizes_rail_cut_or_parent_shutdown() {
    let mut bus = Bus::default();
    let mut clock = Clock::default();
    let mut pmic = Pmic::default();
    let mut rail = GpuRail::new();
    rail.enable(&mut pmic, &mut clock, 13_000_000).unwrap();
    let mut access = Access::new();
    access
        .identify(&mut bus, &mut clock, 13_000_000, &rail)
        .unwrap();
    bus.writes.clear();
    bus.ack = false;
    assert!(matches!(
        access.close(&mut bus, &mut clock, 13_000_000),
        Err(Error::Timeout)
    ));
    assert!(rail.changed());
    assert_eq!(pmic.mutations, [(0x1146, 1)]);
    assert!(
        !bus.writes
            .iter()
            .any(|(a, _)| [0x10006334, 0x10006338, 0x1000633c].contains(a))
    );
}

#[test]
fn axi_idle_matches_both_original_paths_and_busy_states_are_bounded() {
    for sample in [
        0,
        0x4000,
        0x8000,
        0xc000,
        1 << 24,
        (1 << 24) | 0xc000,
        u32::MAX,
    ] {
        for frozen in [false, true] {
            let mut bus = Bus::default();
            let mut clock = Clock {
                frozen,
                ..Clock::default()
            };
            bus.values.insert(Register::AxiStatus.address(), sample);
            let result = Sequence::new(13_000_000)
                .unwrap()
                .protect(&mut bus, &mut clock);
            let expected = match sample {
                0 | 0x0100_0000 | 0x0100_c000 => Ok(()),
                u32::MAX => Err(Error::Transport),
                _ => Err(Error::Timeout),
            };
            assert_eq!(result, expected, "AXI={sample:08x}, frozen={frozen}");
            // Busy/invalid status cannot authorize protection or a power cut.
            assert_eq!(bus.writes.len(), if result.is_ok() { 3 } else { 1 });
            assert_eq!(bus.gpu_reads, 0);
        }
    }
}

#[test]
fn busy_axi_keeps_domains_and_rail_powered_until_a_successful_retry() {
    let mut bus = Bus::default();
    let mut clock = Clock::default();
    let mut pmic = Pmic::default();
    let mut rail = GpuRail::new();
    rail.enable(&mut pmic, &mut clock, 13_000_000).unwrap();
    let mut access = Access::new();
    access
        .identify(&mut bus, &mut clock, 13_000_000, &rail)
        .unwrap();
    bus.values.insert(Register::AxiStatus.address(), 0x4000);
    bus.writes.clear();
    assert!(matches!(
        access.close(&mut bus, &mut clock, 13_000_000),
        Err(Error::Timeout)
    ));
    assert_eq!(bus.values[&0x10006180] & 0xc0800010, 0xc0800010);
    assert_eq!(pmic.mutations, [(0x1146, 1)]);
    assert!(bus.writes.iter().all(|(address, _)| {
        [0x130000b0, 0x13000010, 0x13000180, 0x13000004, 0x10001200].contains(address)
    }));
    bus.values.insert(Register::AxiStatus.address(), 0);
    let closed = access.close(&mut bus, &mut clock, 13_000_000).unwrap();
    rail.restore(&mut pmic, &mut clock, 13_000_000, &closed)
        .unwrap();
    assert_eq!(bus.values[&0x10006180] & 0xc0800010, 0);
    assert_eq!(pmic.mutations, [(0x1146, 1), (0x1146, 0)]);
}

#[test]
fn exact_idle_preface_precedes_gate_cut_and_busy_gpu_keeps_power() {
    for (sample, expected) in [
        (0, Err(Error::Timeout)),
        (4, Ok(())),
        (u32::MAX, Err(Error::Transport)),
    ] {
        for frozen in [false, true] {
            let mut bus = Bus::default();
            bus.values.insert(Register::IdleStatus.address(), sample);
            let mut clock = Clock {
                frozen,
                ..Clock::default()
            };
            let result = Sequence::new(13_000_000)
                .unwrap()
                .quiesce(&mut bus, &mut clock);
            assert_eq!(result, expected);
            assert_eq!(
                bus.writes,
                [
                    (0x130000b0, 0x12340000),
                    (0x13000010, 0x40020008),
                    (0x13000180, 0xabcd0003)
                ]
            );
        }
    }
    let mut bus = Bus::default();
    let mut clock = Clock::default();
    let mut pmic = Pmic::default();
    let mut rail = GpuRail::new();
    let mut access = Access::new();
    rail.enable(&mut pmic, &mut clock, 13_000_000).unwrap();
    access
        .identify(&mut bus, &mut clock, 13_000_000, &rail)
        .unwrap();
    bus.values.insert(Register::IdleStatus.address(), 0);
    bus.writes.clear();
    assert!(matches!(
        access.close(&mut bus, &mut clock, 13_000_000),
        Err(Error::Timeout)
    ));
    assert_eq!(bus.writes.len(), 3);
    assert_eq!(bus.values[&0x10006180] & 0xc0800010, 0xc0800010);
    assert_eq!(pmic.mutations, [(0x1146, 1)]);
    bus.values.insert(Register::IdleStatus.address(), 4);
    let closed = access.close(&mut bus, &mut clock, 13_000_000).unwrap();
    rail.restore(&mut pmic, &mut clock, 13_000_000, &closed)
        .unwrap();
    assert_eq!(pmic.mutations, [(0x1146, 1), (0x1146, 0)]);
}

#[test]
fn a_gate_command_is_not_power_off_proof_both_spm_banks_are_required() {
    for (power_ack, stuck_second) in [(true, false), (false, false), (true, true)] {
        let mut bus = Bus {
            gate_ack: false,
            ..Bus::default()
        };
        let mut clock = Clock::default();
        let mut pmic = Pmic::default();
        let mut rail = GpuRail::new();
        let mut access = Access::new();
        rail.enable(&mut pmic, &mut clock, 13_000_000).unwrap();
        access
            .identify(&mut bus, &mut clock, 13_000_000, &rail)
            .unwrap();
        bus.ack = power_ack;
        if stuck_second {
            bus.stuck_secondary_status = Some(bus.values[&0x10006184]);
        }
        let result = access.close(&mut bus, &mut clock, 13_000_000);
        assert_eq!(bus.values[&0x13000000], 0);
        if power_ack && !stuck_second {
            let proof = result.unwrap();
            assert_eq!(bus.values[&0x10006180] & 0xc0800010, 0);
            assert_eq!(bus.values[&0x10006184] & 0xc0800010, 0);
            assert_eq!(bus.values[&0x10001228] & 0x600000, 0x600000);
            rail.restore(&mut pmic, &mut clock, 13_000_000, &proof)
                .unwrap();
            assert!(!rail.changed());
        } else {
            assert!(matches!(result, Err(Error::Timeout)));
            assert!(rail.changed());
            assert_eq!(pmic.mutations, [(0x1146, 1)]);
        }
    }
}

fn g71() -> (Access, GpuRail, Bus, Clock, Pmic) {
    let mut bus = Bus::default();
    bus.values.insert(Register::Id.address(), 0x60a00002);
    let mut clock = Clock::default();
    let mut pmic = Pmic::default();
    let mut rail = GpuRail::new();
    rail.enable(&mut pmic, &mut clock, 13_000_000).unwrap();
    let mut access = Access::new();
    access
        .identify(&mut bus, &mut clock, 13_000_000, &rail)
        .unwrap();
    bus.writes.clear();
    (access, rail, bus, clock, pmic)
}

struct Bounded<'a, B> {
    bus: &'a mut B,
    reads: u8,
    writes: u8,
}
impl Registers for Bounded<'_, Bus> {
    fn read(&mut self, r: Register) -> Result<u32, Error> {
        self.reads += 1;
        assert!(self.reads <= 1, "one register sample per poll");
        self.bus.read(r)
    }
    fn write(&mut self, r: Register, v: u32) -> Result<(), Error> {
        self.writes += 1;
        assert!(self.writes <= 1, "one mutation per poll");
        self.bus.write(r, v)
    }
}
impl pwrap::Registers for Bounded<'_, Pmic> {
    fn read(&mut self, r: u16) -> Result<u32, pwrap::Error> {
        self.reads += 1;
        assert!(self.reads <= 1);
        self.bus.read(r)
    }
    fn write(&mut self, r: u16, v: u32) -> Result<(), pwrap::Error> {
        self.writes += 1;
        assert!(self.writes <= 1);
        self.bus.write(r, v)
    }
}
fn retire(access: Access, bus: &mut Bus, now: &mut u64) -> power::Closed {
    let mut work = access.begin_retirement(13_000_000, *now).unwrap();
    for _ in 0..128 {
        *now = now.wrapping_add(1300);
        let mut bounded = Bounded {
            bus,
            reads: 0,
            writes: 0,
        };
        if let Some(closed) = work.poll(&mut bounded, *now).unwrap() {
            let count = bounded.bus.writes.len();
            assert!(work.poll(&mut bounded, *now).unwrap().is_some());
            assert_eq!(bounded.bus.writes.len(), count);
            return closed;
        }
    }
    panic!("healthy power sequence failed to finish");
}

#[test]
fn deferred_retirement_matches_cold_off_trace_and_returns_rail_without_waiting() {
    let (mut cold, mut rail, mut expected, mut clock, mut pmic) = g71();
    let closed = cold.close(&mut expected, &mut clock, 13_000_000).unwrap();
    rail.restore(&mut pmic, &mut clock, 13_000_000, &closed)
        .unwrap();
    let (access, mut rail, mut bus, clock, mut pmic) = g71();
    let mut now = clock.ticks;
    let closed = retire(access, &mut bus, &mut now);
    assert_eq!(bus.writes, expected.writes);
    assert!(rail.changed());
    for _ in 0..128 {
        now = now.wrapping_add(1300);
        let mut bounded = Bounded {
            bus: &mut pmic,
            reads: 0,
            writes: 0,
        };
        if rail.poll_restore(&mut bounded, now, &closed).unwrap() {
            assert!(!rail.changed() && !rail.ready());
            assert_eq!(pmic.mutations, [(0x1146, 1), (0x1146, 0)]);
            assert!(rail.poll_restore(&mut pmic, now, &closed).unwrap());
            assert_eq!(pmic.mutations.len(), 2);
            assert!(core::mem::size_of::<power::Retirement>() <= 48);
            assert!(core::mem::size_of::<GpuRail>() <= 128);
            return;
        }
    }
    panic!("rail did not retire");
}

#[test]
fn deferred_power_failure_never_replays_a_write_or_authorizes_rail_cut() {
    let (access, _, mut count, clock, _) = g71();
    let mut now = clock.ticks;
    retire(access, &mut count, &mut now);
    for failure in 1..=count.writes.len() {
        let (access, rail, mut bus, clock, pmic) = g71();
        let mut now = clock.ticks;
        let mut work = access.begin_retirement(13_000_000, now).unwrap();
        bus.fail_at = failure;
        let mut failed = false;
        for _ in 0..128 {
            now = now.wrapping_add(1300);
            match work.poll(&mut bus, now) {
                Err(Error::Transport) => {
                    failed = true;
                    break;
                }
                Ok(None) => {}
                _ => panic!("unexpected power result"),
            }
        }
        assert!(failed, "write {failure}");
        let mutations = bus.writes.len();
        assert!(work.poll(&mut bus, now).is_err());
        assert_eq!(bus.writes.len(), mutations);
        assert!(rail.changed());
        assert_eq!(pmic.mutations, [(0x1146, 1)]);
    }
}

#[test]
fn deferred_close_preserves_both_spm_proofs_and_times_out_even_with_frozen_counter() {
    for frozen in [true, false] {
        for stuck in [
            Register::IdleStatus,
            Register::AxiStatus,
            Register::StatusSecond,
        ] {
            let (access, rail, mut bus, clock, pmic) = g71();
            match stuck {
                Register::StatusSecond => bus.stuck_secondary_status = Some(0xc0800010),
                Register::IdleStatus => {
                    bus.values.insert(stuck.address(), 0);
                }
                Register::AxiStatus => {
                    bus.values.insert(stuck.address(), 0x4000);
                }
                _ => unreachable!(),
            }
            let mut now = clock.ticks;
            let mut work = access.begin_retirement(13_000_000, now).unwrap();
            let mut failed = false;
            for _ in 0..8192 {
                if !frozen {
                    now = now.wrapping_add(1300);
                }
                match work.poll(&mut bus, now) {
                    Err(Error::Timeout) => {
                        failed = true;
                        break;
                    }
                    Ok(None) => {}
                    _ => panic!("uncertain idle/status acknowledged off"),
                }
            }
            assert!(failed);
            assert!(rail.changed());
            assert_eq!(pmic.mutations, [(0x1146, 1)]);
        }
    }
    let (access, _, mut bus, clock, _) = g71();
    let mut work = access.begin_retirement(13_000_000, clock.ticks).unwrap();
    assert!(matches!(
        work.poll(&mut bus, clock.ticks.wrapping_sub(1)),
        Err(Error::Clock)
    ));
    assert!(bus.writes.is_empty());
}

struct FaultPmic {
    bus: Pmic,
    calls: usize,
    fail_at: usize,
    ignore_cut: bool,
}
impl pwrap::Registers for FaultPmic {
    fn read(&mut self, r: u16) -> Result<u32, pwrap::Error> {
        self.calls += 1;
        if self.calls == self.fail_at {
            return Err(pwrap::Error::Transport);
        }
        self.bus.read(r)
    }
    fn write(&mut self, r: u16, v: u32) -> Result<(), pwrap::Error> {
        self.calls += 1;
        if self.calls == self.fail_at {
            return Err(pwrap::Error::Transport);
        }
        if self.ignore_cut && r == pwrap::COMMAND && v == 0x88a30000 {
            return Ok(());
        }
        self.bus.write(r, v)
    }
}

#[test]
fn deferred_pmic_transport_failures_or_ignored_cut_latch_without_completion() {
    for fail_at in 1..=24 {
        let (access, mut rail, mut bus, clock, pmic) = g71();
        let mut now = clock.ticks;
        let closed = retire(access, &mut bus, &mut now);
        let mut pmic = FaultPmic {
            bus: pmic,
            calls: 0,
            fail_at,
            ignore_cut: false,
        };
        let mut failed = false;
        for _ in 0..128 {
            now = now.wrapping_add(1300);
            match rail.poll_restore(&mut pmic, now, &closed) {
                Err(_) => {
                    failed = true;
                    break;
                }
                Ok(false) => {}
                Ok(true) => break,
            }
        }
        if fail_at <= pmic.calls {
            assert!(failed);
            let calls = pmic.calls;
            assert!(rail.poll_restore(&mut pmic, now, &closed).is_err());
            assert_eq!(pmic.calls, calls);
            assert!(rail.changed() && !rail.ready());
        } else {
            assert!(!rail.changed());
        }
    }
    let (access, mut rail, mut bus, clock, pmic) = g71();
    let mut now = clock.ticks;
    let closed = retire(access, &mut bus, &mut now);
    let mut pmic = FaultPmic {
        bus: pmic,
        calls: 0,
        fail_at: 0,
        ignore_cut: true,
    };
    for _ in 0..128 {
        now = now.wrapping_add(1300);
        match rail.poll_restore(&mut pmic, now, &closed) {
            Err(pwrap::Error::Transport) => {
                assert!(rail.changed());
                return;
            }
            Ok(false) => {}
            _ => panic!("missing PMIC readback accepted as rail-off"),
        }
    }
    panic!("ignored PMIC write not detected");
}
