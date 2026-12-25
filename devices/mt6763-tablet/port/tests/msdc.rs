use ogen_t40_port::msdc::{self, Error, Registers, Snapshot};
struct Bus {
    reads: Vec<u16>,
    words: [u32; 11],
    fail: Option<usize>,
}
impl Registers for Bus {
    fn read(&mut self, offset: u16) -> Result<u32, Error> {
        let index = self.reads.len();
        assert_eq!(offset, msdc::OFFSETS[index]);
        self.reads.push(offset);
        if self.fail == Some(index) {
            Err(Error::Transport)
        } else {
            Ok(self.words[index])
        }
    }
}
#[test]
fn passive_snapshot_never_exposes_commands_or_fifo_and_preserves_partial_failures() {
    let mut words = [0; 11];
    words[0] = 0x81;
    let mut bus = Bus {
        reads: vec![],
        words,
        fail: None,
    };
    let snapshot = Snapshot::capture(&mut bus).unwrap();
    assert!(snapshot.command_candidate());
    assert_eq!(bus.reads.len(), 11);
    assert!(!bus.reads.contains(&0x1c));
    for index in 0..11 {
        let mut bus = Bus {
            reads: vec![],
            words,
            fail: Some(index),
        };
        assert!(Snapshot::capture(&mut bus).is_err());
        assert_eq!(bus.reads.len(), index + 1);
    }
    for (index, value) in [(0, 0), (0, 0x85), (7, 1), (8, 1)] {
        let mut test = words;
        test[index] = value;
        let mut bus = Bus {
            reads: vec![],
            words: test,
            fail: None,
        };
        assert!(!Snapshot::capture(&mut bus).unwrap().command_candidate());
    }
    let mut bus = Bus {
        reads: vec![],
        words: [u32::MAX; 11],
        fail: None,
    };
    assert!(!Snapshot::capture(&mut bus).unwrap().readable());
}
