use ogen_t40_port::gpu::{
    irq::Error,
    polarity::{BIT, Line, Polarity, Registers},
};
struct Bus {
    word: u32,
    fail: bool,
    deny: bool,
}
#[test]
fn gpu_and_display_lines_restore_only_their_own_bit() {
    struct Lines {
        word: u32,
        bit: u32,
    }
    impl Registers for Lines {
        fn read(&mut self) -> Result<u32, Error> {
            Ok(self.word)
        }
        fn write(&mut self, v: u32) -> Result<(), Error> {
            assert_eq!((self.word ^ v) & !self.bit, 0);
            self.word = v;
            Ok(())
        }
    }
    for (line, id, bit) in [
        (Line::Control, 290, 4),
        (Line::Mmu, 291, 8),
        (Line::Job, 292, 16),
        (Line::Ovl0, 246, 1 << 22),
    ] {
        assert_eq!(line.intid(), id);
        assert_eq!(line.bit(), bit);
        for initial in [0, bit, 0xa5a5a5a5, u32::MAX] {
            let mut bus = Lines { word: initial, bit };
            let mut lease = Polarity::new(line);
            lease.configure(&mut bus).unwrap();
            assert_eq!(bus.word, initial | bit);
            bus.word ^= 1 << 17;
            lease.restore(&mut bus).unwrap();
            assert_eq!(bus.word, initial ^ (1 << 17));
        }
    }
}
impl Registers for Bus {
    fn read(&mut self) -> Result<u32, Error> {
        Ok(self.word)
    }
    fn write(&mut self, value: u32) -> Result<(), Error> {
        assert_eq!((self.word ^ value) & !BIT, 0, "other peripheral changed");
        if !self.deny {
            self.word = value;
        }
        if self.fail {
            Err(Error::Transport)
        } else {
            Ok(())
        }
    }
}
#[test]
fn inversion_and_restore_preserve_other_lines_even_when_they_change() {
    for initial in [0, BIT, 0xa5a5a5a5, u32::MAX] {
        let mut bus = Bus {
            word: initial,
            fail: false,
            deny: false,
        };
        let mut lease = Polarity::default();
        lease.configure(&mut bus).unwrap();
        assert_eq!(lease.before(), Some(initial));
        assert_eq!(lease.configured(), Some(initial | BIT));
        bus.word ^= 1 << 17;
        lease.restore(&mut bus).unwrap();
        assert_eq!(bus.word, initial ^ (1 << 17));
        assert_eq!(lease.configure(&mut bus), Err(Error::Owned));
    }
}
#[test]
fn partial_or_ignored_mutation_preserves_recovery_intent() {
    for deny in [false, true] {
        let mut bus = Bus {
            word: 0x100,
            fail: !deny,
            deny,
        };
        let mut lease = Polarity::default();
        assert_eq!(
            lease.configure(&mut bus),
            Err(if deny {
                Error::Readback
            } else {
                Error::Transport
            })
        );
        assert_eq!(lease.before(), Some(0x100));
        bus.fail = false;
        bus.deny = false;
        lease.restore(&mut bus).unwrap();
        assert_eq!(bus.word, 0x100);
    }
    let mut bus = Bus {
        word: 0,
        fail: false,
        deny: false,
    };
    let mut lease = Polarity::default();
    lease.configure(&mut bus).unwrap();
    bus.deny = true;
    assert_eq!(lease.restore(&mut bus), Err(Error::Readback));
    bus.deny = false;
    lease.restore(&mut bus).unwrap();
    assert_eq!(bus.word, 0);
}
