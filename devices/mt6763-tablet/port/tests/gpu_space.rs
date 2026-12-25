use gen_boot::Region;
use ogen_t40_port::gpu::{
    arena::{Error as ArenaError, Memory},
    cache::Access,
    memory::{Error, Register, Registers},
    power::Counter,
    scene::{
        Demand,
        layout::{Configuration, Layout},
        space::Space,
    },
};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

struct Ram {
    base: u64,
    words: Vec<u64>,
}
impl Memory for Ram {
    fn base(&self) -> u64 {
        self.base
    }
    fn words(&self) -> usize {
        self.words.len()
    }
    fn read(&mut self, i: usize) -> Result<u64, ArenaError> {
        self.words.get(i).copied().ok_or(ArenaError::Bounds)
    }
    fn write(&mut self, i: usize, v: u64) -> Result<(), ArenaError> {
        *self.words.get_mut(i).ok_or(ArenaError::Bounds)? = v;
        Ok(())
    }
    fn publish(&mut self) {}
}
#[derive(Default)]
struct Model {
    words: BTreeMap<u16, u32>,
    writes: Vec<(u16, u32)>,
    root: u32,
    fail: Option<usize>,
    ignore: Option<usize>,
}
#[derive(Clone)]
struct Bus(Rc<RefCell<Model>>);
impl Registers for Bus {
    fn read(&mut self, reg: Register) -> Result<u32, Error> {
        Ok(*self.0.borrow().words.get(&reg.offset()).unwrap_or(&0))
    }
    fn write(&mut self, reg: Register, value: u32) -> Result<(), Error> {
        let mut m = self.0.borrow_mut();
        assert!(reg.permits_raster_write(value) || (reg.offset() == 0x2400 && value == m.root));
        let at = m.writes.len();
        m.writes.push((reg.offset(), value));
        if m.fail == Some(at) {
            return Err(Error::Transport);
        }
        if m.ignore == Some(at) {
            return Ok(());
        }
        match reg.offset() {
            0x180 => {
                m.words.insert(0x140, value);
            }
            0x190 => {
                m.words.insert(0x150, value);
            }
            0x1a0 => {
                m.words.insert(0x160, value);
            }
            0x1c0 => {
                m.words.insert(0x140, 0);
            }
            0x1d0 => {
                m.words.insert(0x150, 0);
            }
            0x1e0 => {
                m.words.insert(0x160, 0);
            }
            0x24 => {
                *m.words.entry(0x20).or_default() &= !value;
            }
            0x30 => {
                *m.words.entry(0x20).or_default() |= 0x20000;
            }
            _ => {
                m.words.insert(reg.offset(), value);
            }
        }
        Ok(())
    }
}
struct Clock(u64);
impl Counter for Clock {
    fn now(&mut self) -> u64 {
        self.0 += 100;
        self.0
    }
}
fn begin() -> (Space<Bus>, Rc<RefCell<Model>>) {
    let layout = Layout::claim_public(
        Region::new(0x48000000, 0x3000000).unwrap(),
        Region::new(0x48200000, 0x2000000).unwrap(),
        [],
        Region::new(0x7f140000, 0xdb0000).unwrap(),
        Configuration {
            logical: [8, 8],
            atlas: [1, 1],
            logo: 1,
            demand: Demand {
                passes: 4,
                draw_batches: 4,
                instances: 4,
                instance_bytes: 512,
                vertex_bytes: 2304,
            },
            tiler_heap_bytes: 4 * 1024 * 1024,
        },
    )
    .unwrap();
    let region = layout.tables();
    let tables = layout
        .stage_tables(&mut Ram {
            base: region.start,
            words: vec![0; region.size as usize / 8],
        })
        .unwrap();
    let model = Rc::new(RefCell::new(Model {
        root: region.start as u32 | 7,
        ..Model::default()
    }));
    for (r, v) in [
        (0, 0x60a00002),
        (0x14, 0x2830),
        (0x18, 0xff),
        (0x1c, 7),
        (0xc0, 0x20e),
        (0xc4, 0x4fe),
        (0x100, 3),
        (0x110, 1),
        (0x120, 1),
    ] {
        model.borrow_mut().words.insert(r, v);
    }
    let mut space = Space::new(Bus(model.clone()), tables);
    space.open(&mut Clock(0), 13_000_000).unwrap();
    (space, model)
}
fn retire(space: &mut Space<Bus>) -> Result<(), Error> {
    for n in 1..200 {
        if space.retire(n * 100)? {
            return Ok(());
        }
    }
    Err(Error::Timeout)
}
#[test]
fn retirement_cleans_then_stops_shaders_tiler_as_l2_before_electrical_close() {
    let (mut space, m) = begin();
    let before = m.borrow().writes.len();
    retire(&mut space).unwrap();
    assert!(space.retired());
    let m = m.borrow();
    let writes = &m.writes[before..];
    let index = |w| writes.iter().position(|entry| *entry == w).unwrap();
    assert!(index((0x30, 8)) < index((0x1c0, 3)));
    assert!(index((0x1c0, 3)) < index((0x1d0, 1)));
    assert!(index((0x1d0, 1)) < index((0x2400, 0)));
    assert!(index((0x2400, 0)) < index((0x1e0, 1)));
    assert_eq!(writes.iter().filter(|&&w| w == (0x30, 8)).count(), 2);
    drop(m);
    assert!(space.check_faults().is_err());
    assert!(space.retire(10).unwrap());
}
#[test]
fn every_retirement_write_failure_quarantines_the_space() {
    let (mut base, m) = begin();
    let before = m.borrow().writes.len();
    retire(&mut base).unwrap();
    let count = m.borrow().writes.len() - before;
    for n in 0..count {
        let (mut space, m) = begin();
        m.borrow_mut().fail = Some(before + n);
        assert_eq!(retire(&mut space), Err(Error::Transport));
        assert!(!space.retired());
        assert_eq!(space.retire(40_000), Err(Error::Precondition));
    }
}
#[test]
fn ignored_poweroff_or_root_write_never_authorizes_electrical_close() {
    let (mut base, m) = begin();
    let before = m.borrow().writes.len();
    retire(&mut base).unwrap();
    let writes = m.borrow().writes[before..].to_vec();
    for reg in [0x1c0, 0x1d0, 0x2400, 0x1e0] {
        let (mut space, m) = begin();
        let at = writes.iter().position(|&(r, _)| r == reg).unwrap();
        m.borrow_mut().ignore = Some(before + at);
        assert!(retire(&mut space).is_err());
        assert!(matches!(
            space.retire(6_500_100),
            Err(Error::Timeout | Error::Precondition)
        ));
        assert!(!space.retired());
    }
}
#[test]
fn reversed_time_and_busy_job_keep_the_address_space_owned() {
    let (mut space, _) = begin();
    assert!(!space.retire(100).unwrap());
    assert_eq!(space.retire(99), Err(Error::Clock));
    let (mut space, m) = begin();
    m.borrow_mut().words.insert(0x18e0, 1);
    assert_eq!(space.retire(100), Err(Error::Readback));
    assert!(!space.retired());
}
