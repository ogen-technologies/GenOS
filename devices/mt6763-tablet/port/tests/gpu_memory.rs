use gen_boot::Region;
use ogen_t40_port::gpu::{
    arena::{self, Arena, EmptyRoot, Memory},
    memory::{self, Error, Register, Registers},
    power::Counter,
};
use std::{cell::Cell, collections::BTreeMap, rc::Rc};
fn claim() -> Arena {
    Arena::claim(Region::new(0x40080000, 0xc800000).unwrap(), []).unwrap()
}
struct Ram {
    words: Vec<u64>,
    base: u64,
    published: usize,
    corrupt: Rc<Cell<bool>>,
}
impl Default for Ram {
    fn default() -> Self {
        Self {
            words: vec![0; arena::WORDS],
            base: arena::BASE,
            published: 0,
            corrupt: Rc::new(Cell::new(false)),
        }
    }
}
impl Memory for Ram {
    fn base(&self) -> u64 {
        self.base
    }
    fn words(&self) -> usize {
        self.words.len()
    }
    fn read(&mut self, i: usize) -> Result<u64, arena::Error> {
        Ok(self.words[i] ^ u64::from(self.corrupt.get() && i == arena::WORDS - 1))
    }
    fn write(&mut self, i: usize, v: u64) -> Result<(), arena::Error> {
        self.words[i] = v;
        Ok(())
    }
    fn publish(&mut self) {
        self.published += 1;
    }
}
#[derive(Default)]
struct Clock {
    ticks: u64,
    frozen: bool,
    calls: usize,
}
impl Counter for Clock {
    fn now(&mut self) -> u64 {
        self.calls += 1;
        if !self.frozen {
            self.ticks = self.ticks.wrapping_add(1000);
        }
        self.ticks
    }
}
struct Bus {
    words: BTreeMap<u16, u32>,
    writes: Vec<(u16, u32)>,
    fail: usize,
    applied: bool,
    stuck_as: bool,
    no_clean: bool,
    ignore_clear: bool,
    fault_on_power: bool,
    corrupt: Option<Rc<Cell<bool>>>,
    reads: usize,
}
impl Default for Bus {
    fn default() -> Self {
        Self {
            words: [
                (0, 0x60a00002),
                (0x14, 0x2830),
                (0x18, 0xff),
                (0x1c, 7),
                (0x120, 1),
                (0x300, 1),
                (0x304, 31),
            ]
            .into(),
            writes: vec![],
            fail: 0,
            applied: false,
            stuck_as: false,
            no_clean: false,
            ignore_clear: false,
            fault_on_power: false,
            corrupt: None,
            reads: 0,
        }
    }
}
impl Registers for Bus {
    fn read(&mut self, r: Register) -> Result<u32, Error> {
        self.reads += 1;
        Ok(*self.words.get(&r.offset()).unwrap_or(&0))
    }
    fn write(&mut self, r: Register, v: u32) -> Result<(), Error> {
        assert!(r.permits_write(v));
        let offset = r.offset();
        self.writes.push((offset, v));
        let failed = self.writes.len() == self.fail;
        if failed && !self.applied {
            return Err(Error::Transport);
        }
        match offset {
            0x1a0 => {
                self.words.insert(0x160, 1);
                if self.fault_on_power {
                    self.words.insert(0x20, 1);
                }
            }
            0x1e0 => {
                self.words.insert(0x160, 0);
                if let Some(c) = &self.corrupt {
                    c.set(true);
                }
            }
            0x24 => {
                if !self.ignore_clear {
                    *self.words.entry(0x20).or_default() &= !v;
                }
            }
            0x30 => {
                if !self.no_clean {
                    *self.words.entry(0x20).or_default() |= 0x20000;
                }
            }
            0x2418 => {
                if self.stuck_as {
                    self.words.insert(0x2428, 1);
                }
            }
            0x2400 | 0x2404 | 0x2408 | 0x240c => {
                self.words.insert(offset, v);
            }
            _ => panic!("job/other-AS/clock/coherency write"),
        }
        if failed {
            Err(Error::Transport)
        } else {
            Ok(())
        }
    }
}
fn run(b: &mut Bus, c: &mut Clock) -> memory::Report {
    let mut ram = Ram::default();
    let mut root = EmptyRoot::prepare(claim(), &mut ram).unwrap();
    memory::run(b, c, &mut root, 13_000_000)
}
#[test]
fn scratch_rejects_foreign_overflowing_and_adjacent_overlap_claims() {
    assert!(Arena::claim(Region::new(0, 0x48000000).unwrap(), []).is_err());
    assert!(
        Arena::claim(
            Region {
                start: u64::MAX,
                size: 16
            },
            []
        )
        .is_err()
    );
    for r in [
        Region::new(arena::BASE, 1).unwrap(),
        Region::new(arena::BASE - 4096, 4097).unwrap(),
        Region::new(arena::BASE + arena::BYTES as u64 - 1, 4096).unwrap(),
        Region {
            start: u64::MAX,
            size: 16,
        },
    ] {
        assert!(Arena::claim(Region::new(0x40080000, 0xc800000).unwrap(), [r]).is_err());
    }
    assert!(
        Arena::claim(
            Region::new(0x40080000, 0xc800000).unwrap(),
            [
                Region::new(arena::BASE - 4096, 4096).unwrap(),
                Region::new(arena::BASE + arena::BYTES as u64, 4096).unwrap()
            ]
        )
        .is_ok()
    );
}
#[test]
fn root_contains_only_legacy_invalid_entries_and_binds_the_exact_cpu_mapping() {
    let mut ram = Ram::default();
    {
        let mut root = EmptyRoot::prepare(claim(), &mut ram).unwrap();
        assert_eq!(root.address(), 0x48001000);
        root.verify().unwrap();
    }
    assert!(ram.words[512..1024].iter().all(|&w| w == 2));
    assert_ne!(ram.words[0], ram.words[1024]);
    assert!(ram.published >= 2);
    ram.base += 4096;
    assert!(EmptyRoot::prepare(claim(), &mut ram).is_err());
    ram.base = arena::BASE;
    ram.words.pop();
    assert!(EmptyRoot::prepare(claim(), &mut ram).is_err());
}
#[test]
fn two_empty_cycles_retire_before_cache_poweroff_and_never_publish_a_job() {
    let mut b = Bus::default();
    let r = run(&mut b, &mut Clock::default());
    assert_eq!(r.code(), 0x207);
    assert!(r.safe_to_close());
    assert_eq!(b.words[&0x2400], 0);
    assert_eq!(b.words[&0x160], 0);
    assert_eq!(
        b.writes
            .iter()
            .filter(|&&(o, v)| o == 0x2400 && v == 0x48001007)
            .count(),
        2
    );
    assert_eq!(
        b.writes
            .iter()
            .filter(|&&(o, v)| o == 0x2400 && v == 0)
            .count(),
        2
    );
    let revoke = b
        .writes
        .iter()
        .rposition(|&(o, v)| o == 0x2400 && v == 0)
        .unwrap();
    let off = b.writes.iter().position(|&(o, _)| o == 0x1e0).unwrap();
    assert!(revoke < off);
}
#[test]
fn owned_sources_unknown_models_and_other_address_spaces_refuse_without_mutation() {
    for (reg, v) in [
        (0, 0x60000002),
        (0x14, 0x3030),
        (0x18, 1),
        (0x28, 0x100),
        (0x68, 1),
        (0x1008, 1),
        (0x1010, 1),
        (0x1824, 8),
        (0x18e0, 1),
        (0x2008, 1),
        (0x2440, 0x48001007),
        (0x2470, 6),
        (0x2404, 1),
        (0x140, 3),
        (0x160, 1),
        (0x220, 1),
    ] {
        let mut b = Bus::default();
        b.words.insert(reg, v);
        let r = run(&mut b, &mut Clock::default());
        assert!(r.error.is_some(), "reg {reg:x}");
        assert!(b.writes.is_empty());
        assert!(!r.safe_to_close());
    }
}
#[test]
fn interrupted_writes_keep_failure_and_only_confirmed_revocation_releases_power() {
    let mut good = Bus::default();
    run(&mut good, &mut Clock::default());
    for applied in [false, true] {
        for fail in 1..=good.writes.len() {
            let mut b = Bus {
                fail,
                applied,
                ..Default::default()
            };
            let r = run(&mut b, &mut Clock::default());
            assert!(r.error.is_some() || r.close_error.is_some(), "write {fail}");
            assert_ne!(r.code(), 0x207);
            if r.safe_to_close() {
                assert_eq!(b.words.get(&0x2400).copied().unwrap_or(0), 0);
                assert_eq!(b.words.get(&0x160).copied().unwrap_or(0), 0);
            }
            if !r.root_retired {
                assert!(!b.writes.iter().any(|&(o, _)| o == 0x1e0));
            }
        }
    }
}
#[test]
fn stuck_mmu_with_frozen_or_wrapping_counter_is_bounded_and_keeps_the_arena() {
    for frozen in [false, true] {
        let mut b = Bus {
            stuck_as: true,
            ..Default::default()
        };
        let mut c = Clock {
            ticks: u64::MAX - 1000,
            frozen,
            calls: 0,
        };
        let r = run(&mut b, &mut c);
        assert_eq!(r.error, Some(Error::Timeout));
        assert_eq!(r.close_error, Some(Error::Timeout));
        assert!(!r.safe_to_close());
        assert!(c.calls <= 200_010);
        assert!(b.reads < 610_000);
        assert!(!b.writes.iter().any(|&(o, _)| o == 0x1e0));
        assert_eq!(b.words[&0x2400], 0x48001007);
    }
}
#[test]
fn stale_clean_completion_faults_and_missing_ack_cannot_authorize_l2_shutdown() {
    for mode in 0..3 {
        let mut b = Bus {
            no_clean: mode == 0,
            ignore_clear: mode == 1,
            fault_on_power: mode == 2,
            ..Default::default()
        };
        if mode == 1 {
            b.words.insert(0x20, 0x20000);
        }
        let r = run(&mut b, &mut Clock::default());
        assert!(!r.safe_to_close());
        assert!(r.close_error.is_some());
        assert!(!b.writes.iter().any(|&(o, _)| o == 0x1e0));
        if mode == 1 {
            assert!(!b.writes.iter().any(|&(o, _)| o == 0x30));
        }
        if mode == 2 {
            assert_eq!(b.words[&0x20], 1);
        }
    }
}
#[test]
fn changed_guard_prevents_success_even_after_hardware_cleanup() {
    let mut ram = Ram::default();
    let mut b = Bus {
        corrupt: Some(ram.corrupt.clone()),
        ..Default::default()
    };
    let mut root = EmptyRoot::prepare(claim(), &mut ram).unwrap();
    let r = memory::run(&mut b, &mut Clock::default(), &mut root, 13_000_000);
    assert_eq!(r.error, Some(Error::Memory));
    assert!(!r.safe_to_close());
    assert!(!r.guards_ok);
}
