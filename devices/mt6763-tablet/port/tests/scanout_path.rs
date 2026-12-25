use ogen_t40_port::scanout::{
    observation::Error,
    path::{Observation, READS, Register, Registers},
};

// Independent wire order: this list also limits the mock's physical window.
fn addresses() -> Vec<usize> {
    let mut result = vec![0x14017380, 0x1401738c];
    result.extend([0, 4, 0x10, 0x14, 0x18, 0x24, 0x2c, 0xf00].map(|v| 0x1400b000 + v));
    result.extend([0, 8, 12, 16, 20].map(|v| 0x14014000 + v));
    result.extend([0, 4, 8].map(|v| 0x14016000 + v));
    for id in 0..4 {
        result.extend([0, 4, 8, 12, 16].map(|v| 0x14016020 + id * 32 + v));
    }
    result
}
#[derive(Default)]
struct Bus {
    count: usize,
    change: Option<usize>,
    fail: Option<usize>,
}
impl Registers for Bus {
    fn read(&mut self, reg: Register) -> Result<u32, Error> {
        let n = self.count;
        self.count += 1;
        assert!(n < READS);
        assert_eq!(reg.block().address() + reg.offset(), addresses()[n % 38]);
        if self.fail == Some(n) {
            return Err(Error::Transport);
        }
        Ok(n as u32 % 38 + u32::from(self.change == Some(n)) * 100)
    }
}
#[test]
fn snapshot_is_bounded_complete_and_encodes_its_reserved_words() {
    let mut bus = Bus::default();
    let snapshot = Observation::capture(&mut bus).unwrap();
    assert_eq!(bus.count, READS);
    assert_eq!(snapshot.changed(), 0);
    assert_eq!(&snapshot.words()[38..], &[0, 0]);
    let words: Vec<_> = snapshot
        .encoded()
        .flat_map(|(a, b)| [a as u32, (a >> 32) as u32, b as u32, (b >> 32) as u32])
        .collect();
    assert_eq!(words, snapshot.words());
    assert_eq!(&words[..38], &(0..38).collect::<Vec<u32>>());
}
#[test]
fn every_changed_word_is_reported_even_dynamic_status_and_disabled_mutexes() {
    for index in 0..38 {
        let mut bus = Bus {
            change: Some(38 + index),
            ..Bus::default()
        };
        let snapshot = Observation::capture(&mut bus).unwrap();
        assert_eq!(snapshot.changed(), 1 << index);
        assert_eq!(bus.count, READS);
    }
}
#[test]
fn failed_reads_never_yield_a_partial_snapshot_or_retry() {
    for index in 0..READS {
        let mut bus = Bus {
            fail: Some(index),
            ..Bus::default()
        };
        assert!(matches!(
            Observation::capture(&mut bus),
            Err(Error::Transport)
        ));
        assert_eq!(bus.count, index + 1);
    }
}
