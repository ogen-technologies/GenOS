extern crate std;
use super::*;
use std::vec::Vec;

struct Clock {
    tick: u64,
    step: u64,
}
impl Default for Clock {
    fn default() -> Self {
        Self {
            tick: u64::MAX - 13_000,
            step: 13_000,
        }
    }
}
impl Counter for Clock {
    fn now(&mut self) -> u64 {
        self.tick = self.tick.wrapping_add(self.step);
        self.tick
    }
}
struct Bus {
    words: [u32; PROPERTY_COUNT],
    raw: u32,
    mask: u32,
    writes: Vec<(Register, u32)>,
    reads: usize,
    commands: usize,
    countdown: usize,
    missing: bool,
    stuck_clear: bool,
    stuck_mask: bool,
    failed_write: usize,
    changed_after_reset: bool,
    fault: bool,
}
impl Default for Bus {
    fn default() -> Self {
        let mut words = [0; PROPERTY_COUNT];
        words[..8].copy_from_slice(&[0x60a00002, 0x07120206, 0, 0x809, 1, 0x2830, 0xff, 7]);
        words[33] = 3;
        words[35] = 1;
        words[37] = 1;
        Self {
            words,
            raw: RESET,
            mask: u32::MAX,
            writes: Vec::new(),
            reads: 0,
            commands: 0,
            countdown: 0,
            missing: false,
            stuck_clear: false,
            stuck_mask: false,
            failed_write: 0,
            changed_after_reset: false,
            fault: false,
        }
    }
}
impl Registers for Bus {
    fn read(&mut self, r: Register) -> Result<u32, Error> {
        self.reads += 1;
        if r == Register::RAW {
            if self.countdown > 0 {
                self.countdown -= 1;
                if self.countdown == 0 && !self.missing {
                    self.raw |= if self.fault { 1 } else { RESET };
                }
            }
            return Ok(self.raw);
        }
        if r == Register::MASK {
            return Ok(self.mask);
        }
        if r == Register::STATUS {
            return Ok(self.raw & self.mask);
        }
        let i = PROPERTY_OFFSETS
            .iter()
            .position(|offset| *offset == r.offset())
            .expect("read allowlist");
        Ok(self.words[i] ^ u32::from(i == 8 && self.commands > 0 && self.changed_after_reset))
    }
    fn write(&mut self, r: Register, value: u32) -> Result<(), Error> {
        assert!(r.permits_write(value));
        self.writes.push((r, value));
        if self.writes.len() == self.failed_write {
            return Err(Error::Transport);
        }
        if r == Register::MASK && !self.stuck_mask {
            self.mask = value;
        }
        if r == Register::CLEAR && !self.stuck_clear {
            self.raw &= !value;
        }
        if r == Register::COMMAND {
            self.commands += 1;
            self.countdown = 3;
        }
        Ok(())
    }
}
#[test]
fn cold_reset_must_clear_stale_completion_then_complete_twice_without_irq_or_dma() {
    let mut bus = Bus::default();
    let r = run(&mut bus, &mut Clock::default(), 13_000_000);
    assert_eq!(r.code(), 3);
    assert_eq!(r.resets_completed, 2);
    assert!(r.stable);
    assert_eq!(bus.mask, 0);
    assert_eq!(bus.raw, 0);
    assert_eq!(bus.commands, 2);
    assert_eq!(r.properties, Some(bus.words));
    let one = [
        (Register::MASK, 0),
        (Register::CLEAR, RESET),
        (Register::COMMAND, 1),
        (Register::CLEAR, RESET),
    ];
    assert_eq!(bus.writes, one.repeat(2));
}
#[test]
fn no_broader_commands_masks_or_properties_can_be_created() {
    let reference: Vec<u16> = include_str!("../../../../reference/gpu-control-properties.txt")
        .lines()
        .map(|line| u16::from_str_radix(line, 16).unwrap())
        .collect();
    assert_eq!(PROPERTY_OFFSETS.as_slice(), reference);
    assert!(Register::property(PROPERTY_COUNT).is_none());
    for index in 0..PROPERTY_COUNT {
        let r = Register::property(index).unwrap();
        assert!(r.address() < 0x13041000);
        for v in [0, 1, 2, RESET, u32::MAX] {
            assert!(!r.permits_write(v));
        }
    }
    for r in [
        Register::RAW,
        Register::CLEAR,
        Register::MASK,
        Register::STATUS,
        Register::COMMAND,
    ] {
        for v in [0, 1, 2, 4, RESET, u32::MAX] {
            assert_eq!(
                r.permits_write(v),
                matches!((r.offset(), v), (0x24, 256) | (0x28, 0) | (0x30, 1))
            );
        }
    }
}
#[test]
fn stuck_clear_or_unmasked_interrupts_never_send_a_reset() {
    for stuck_mask in [false, true] {
        let mut bus = Bus {
            stuck_clear: !stuck_mask,
            stuck_mask,
            ..Default::default()
        };
        let r = run(&mut bus, &mut Clock::default(), 13_000_000);
        assert_ne!(r.code(), 3);
        assert_eq!(bus.commands, 0);
        assert!(!r.stable);
    }
}
#[test]
fn missing_completion_is_bounded_even_with_a_frozen_counter() {
    for step in [0, 13_000] {
        let mut bus = Bus {
            missing: true,
            ..Default::default()
        };
        let r = run(&mut bus, &mut Clock { tick: 0, step }, 13_000_000);
        assert_eq!(r.error, Some(Error::Timeout));
        assert_eq!(r.phase, Phase::Reset);
        assert_eq!(r.resets_completed, 0);
        assert!(bus.reads <= MAX_POLLS + PROPERTY_COUNT + 4);
        assert_eq!(bus.commands, 1);
    }
}
#[test]
fn every_interrupted_write_stops_the_probe_without_retries_or_success() {
    for failed_write in 1..=8 {
        let mut bus = Bus {
            failed_write,
            ..Default::default()
        };
        let r = run(&mut bus, &mut Clock::default(), 13_000_000);
        assert_eq!(r.error, Some(Error::Transport));
        assert_ne!(r.code(), 3);
        assert_eq!(bus.writes.len(), failed_write);
        assert!(r.resets_completed < 2);
    }
}
#[test]
fn fault_topology_or_property_instability_cannot_confirm_reset_qualification() {
    let mut bus = Bus {
        fault: true,
        ..Default::default()
    };
    assert_eq!(
        run(&mut bus, &mut Clock::default(), 13_000_000).error,
        Some(Error::Fault)
    );
    let mut bus = Bus {
        changed_after_reset: true,
        ..Default::default()
    };
    let r = run(&mut bus, &mut Clock::default(), 13_000_000);
    assert_eq!(r.error, Some(Error::Changed));
    assert_eq!(r.resets_completed, 1);
    for (index, value, error) in [
        (0, 0x60000002, Error::Changed),
        (6, u32::MAX, Error::Topology),
        (33, 0, Error::Topology),
    ] {
        let mut bus = Bus::default();
        bus.words[index] = value;
        assert_eq!(
            run(&mut bus, &mut Clock::default(), 13_000_000).error,
            Some(error)
        );
        assert!(bus.writes.is_empty());
    }
}
#[test]
fn wrong_timer_or_missing_power_lease_never_touches_gpu_registers() {
    let mut bus = Bus::default();
    let mut clock = Clock::default();
    assert_eq!(run(&mut bus, &mut clock, 0).error, Some(Error::Clock));
    let mut access = crate::gpu::power::Access::new();
    assert_eq!(
        access.reset_probe(&mut bus, &mut clock, 13_000_000).error,
        Some(Error::Precondition)
    );
    assert_eq!(bus.reads, 0);
    assert!(bus.writes.is_empty());
}
