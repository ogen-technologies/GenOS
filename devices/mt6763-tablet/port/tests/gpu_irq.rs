use ogen_t40_port::gpu::irq::{Error, Lease, LevelSource, Registers, Security};
use ogen_t40_port::interrupts::line::Line;
use std::collections::BTreeMap;
struct Bus {
    line: Line,
    words: BTreeMap<u32, u32>,
    priority: u8,
    route: u64,
    writes: Vec<(u32, u64)>,
    deny: bool,
    stuck: bool,
    fail: usize,
    asserted: bool,
}
impl Default for Bus {
    fn default() -> Self {
        Self {
            line: Line::Control,
            words: [
                (0, 0x12),
                (4, 15),
                (0xffe8, 0x30),
                (0xa4, 0),
                (0x124, 0),
                (0x224, 0),
                (0x324, 0),
                (0xc48, 0xa5a5a5a5),
            ]
            .into(),
            priority: 0xa0,
            route: 2,
            writes: Vec::new(),
            deny: false,
            stuck: false,
            fail: 0,
            asserted: false,
        }
    }
}
impl Bus {
    fn canonical(&self, register: u32) -> u32 {
        for base in [0x80, 0x100, 0x180, 0x200, 0x280, 0x300] {
            if register == self.line.word_offset(base) {
                return base + 0x24;
            }
        }
        if register == self.line.configuration() {
            return 0xc48;
        }
        register
    }
    fn mutation(&mut self, r: u32, v: u64) -> Result<(), Error> {
        self.writes.push((r, v));
        if self.writes.len() == self.fail {
            Err(Error::Transport)
        } else {
            Ok(())
        }
    }
}
impl Registers for Bus {
    fn read32(&mut self, r: u32) -> Result<u32, Error> {
        assert!(self.line.readable(r));
        let r = self.canonical(r);
        if r == 0x224 && self.asserted {
            return Ok(self.words[&r] | self.line.bit());
        }
        if self.stuck && r == 0 && !self.writes.is_empty() {
            return Ok(0x80000012);
        }
        Ok(*self.words.get(&r).expect("read outside SPI lease"))
    }
    fn write32(&mut self, r: u32, v: u32) -> Result<(), Error> {
        self.mutation(r, u64::from(v))?;
        assert!(self.line.writable(r, v, self.words[&0xc48]));
        let r = self.canonical(r);
        if r != 0xc48 {
            assert_eq!(v, self.line.bit());
        }
        if self.deny {
            return Ok(());
        }
        match r {
            0x1a4 => *self.words.get_mut(&0x124).unwrap() &= !v,
            0x124 => *self.words.get_mut(&0x124).unwrap() |= v,
            0x2a4 => *self.words.get_mut(&0x224).unwrap() &= !v,
            0xc48 => {
                self.words.insert(r, v);
            }
            _ => panic!("global/group/other IRQ mutation"),
        }
        Ok(())
    }
    fn priority(&mut self, id: u32) -> Result<u8, Error> {
        assert_eq!(id, self.line.intid());
        Ok(if self.deny { 0 } else { self.priority })
    }
    fn set_priority(&mut self, id: u32, v: u8) -> Result<(), Error> {
        assert_eq!(id, self.line.intid());
        self.mutation(0x400 + self.line.intid(), u64::from(v))?;
        if !self.deny {
            self.priority = v;
        }
        Ok(())
    }
    fn route(&mut self, id: u32) -> Result<u64, Error> {
        assert_eq!(id, self.line.intid());
        Ok(if self.deny { 0 } else { self.route })
    }
    fn set_route(&mut self, id: u32, v: u64) -> Result<(), Error> {
        assert_eq!(id, self.line.intid());
        self.mutation(0x6000 + self.line.intid() * 8, v)?;
        if !self.deny {
            self.route = v;
        }
        Ok(())
    }
}
#[derive(Default)]
struct Source {
    called: bool,
    fail: bool,
}
impl LevelSource for Source {
    fn quiesce(&mut self) -> Result<(), Error> {
        self.called = true;
        if self.fail {
            Err(Error::Readback)
        } else {
            Ok(())
        }
    }
}
#[test]
fn owned_quiescent_level_source_can_discard_stale_pending_but_never_an_active_irq() {
    let mut b = Bus::default();
    b.words.insert(0x224, 0x0100f7ff);
    let mut source = Source::default();
    let mut lease = Lease::new(290, Security::TwoWorlds).unwrap();
    lease.prepare_level(&mut b, &mut source).unwrap();
    assert!(source.called);
    assert_eq!(b.words[&0x224], 0x0100f7fb);
    assert_eq!(b.words[&0x124], 4);
    lease.stop(&mut b).unwrap();
    assert_eq!(b.words[&0x224], 0x0100f7fb); // never re-inject a stale event
    for reg in [0x124, 0x324] {
        let mut b = Bus::default();
        b.words.insert(reg, 4);
        let mut source = Source::default();
        let mut lease = Lease::new(290, Security::TwoWorlds).unwrap();
        assert_eq!(lease.prepare_level(&mut b, &mut source), Err(Error::Owned));
        assert!(!source.called);
        assert!(b.writes.is_empty());
    }
}
#[test]
fn failed_quiescence_or_reasserted_level_never_enables_delivery() {
    for fail in [true, false] {
        let mut b = Bus {
            asserted: !fail,
            ..Default::default()
        };
        let mut source = Source {
            fail,
            ..Default::default()
        };
        let mut lease = Lease::new(290, Security::TwoWorlds).unwrap();
        assert_eq!(
            lease.prepare_level(&mut b, &mut source),
            Err(if fail { Error::Readback } else { Error::Busy })
        );
        assert!(source.called);
        assert!(!b.writes.iter().any(|(r, _)| *r == 0x124));
        if !fail {
            assert_eq!(lease.stop(&mut b), Err(Error::Busy));
        }
        b.asserted = false;
        lease.stop(&mut b).unwrap();
        assert_eq!((b.words[&0x124], b.route, b.priority), (0, 2, 0xa0));
    }
}
#[test]
fn ns_group_raz_is_not_a_security_failure_and_only_owned_fields_change() {
    let mut b = Bus::default();
    let original = b.words.clone();
    let mut lease = Lease::new(290, Security::TwoWorlds).unwrap();
    lease.prepare(&mut b).unwrap();
    assert_eq!(b.words[&0x124], 4);
    assert_eq!(b.words[&0xc48] & !0x30, original[&0xc48] & !0x30);
    lease.stop(&mut b).unwrap();
    assert_eq!(b.words, original);
    assert_eq!((b.route, b.priority), (2, 0xa0));
    assert_eq!(lease.prepare(&mut b), Err(Error::Owned));
}
#[test]
fn inaccessible_secure_irq_is_detected_by_readback_without_group_writes() {
    let mut b = Bus {
        deny: true,
        ..Default::default()
    };
    let mut lease = Lease::new(290, Security::TwoWorlds).unwrap();
    assert_eq!(lease.prepare(&mut b), Err(Error::Readback));
    // An ignored route/config/priority write cannot turn into enabled delivery.
    assert!(!b.writes.iter().any(|(r, _)| *r == 0x124));
}
#[test]
fn wrong_security_busy_owned_or_unsupported_irq_refuses_before_mutation() {
    for (reg, value) in [
        (0, 0x52),
        (4, 1),
        (0x124, 4),
        (0x224, 4),
        (0x324, 4),
        (0xffe8, 0x20),
    ] {
        let mut b = Bus::default();
        b.words.insert(reg, value);
        let mut lease = Lease::new(290, Security::TwoWorlds).unwrap();
        assert!(lease.prepare(&mut b).is_err());
        assert!(b.writes.is_empty());
    }
    for id in [0, 30, 31, 1020, u32::MAX] {
        assert!(Lease::new(id, Security::TwoWorlds).is_err());
    }
}
#[test]
fn active_interrupt_is_never_discarded_and_frozen_rwp_is_bounded() {
    let mut b = Bus::default();
    let mut l = Lease::new(290, Security::TwoWorlds).unwrap();
    l.prepare(&mut b).unwrap();
    b.words.insert(0x324, 4);
    assert_eq!(l.stop(&mut b), Err(Error::Busy));
    assert_eq!(b.words[&0x324], 4);
    b.words.insert(0x324, 0);
    l.stop(&mut b).unwrap();
    let mut b = Bus {
        stuck: true,
        ..Default::default()
    };
    let mut l = Lease::new(290, Security::TwoWorlds).unwrap();
    assert_eq!(l.prepare(&mut b), Err(Error::Busy));
    assert_eq!(b.writes.len(), 1);
    b.stuck = false;
    l.stop(&mut b).unwrap();
}
#[test]
fn every_interrupted_prepare_write_is_restorable_and_never_loses_intent() {
    for fail in 1..=6 {
        let mut b = Bus {
            fail,
            ..Default::default()
        };
        let original = b.words.clone();
        let mut l = Lease::new(290, Security::TwoWorlds).unwrap();
        assert!(l.prepare(&mut b).is_err());
        b.fail = 0;
        l.stop(&mut b).unwrap();
        assert_eq!(b.words, original);
        assert_eq!((b.route, b.priority), (2, 0xa0));
    }
}

#[test]
fn every_board_line_uses_its_exact_lease_fields_and_restores_after_partial_prepare() {
    for line in [Line::Control, Line::Mmu, Line::Job, Line::Ovl0] {
        let mut baseline = Bus {
            line,
            ..Bus::default()
        };
        let mut route = Lease::new(line.intid(), Security::TwoWorlds).unwrap();
        let before = route.snapshot(&mut baseline).unwrap();
        route.prepare(&mut baseline).unwrap();
        let mutations = baseline.writes.len();
        assert_eq!(baseline.words[&0x124], line.bit());
        route.stop(&mut baseline).unwrap();
        assert_eq!(route.snapshot(&mut baseline).unwrap(), before);
        for fail in 1..=mutations {
            let mut bus = Bus {
                line,
                fail,
                ..Bus::default()
            };
            let mut lease = Lease::new(line.intid(), Security::TwoWorlds).unwrap();
            assert_eq!(lease.prepare(&mut bus), Err(Error::Transport));
            bus.fail = 0;
            lease.stop(&mut bus).unwrap();
            assert_eq!(lease.snapshot(&mut bus).unwrap(), before);
        }
    }
}
