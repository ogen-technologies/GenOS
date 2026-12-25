use gen_boot::Region;
use ogen_t40_port::gpu::{
    arena::{Error, Memory},
    stream_image as s,
};
use std::{cell::RefCell, rc::Rc};
struct Ram {
    base: u64,
    words: Rc<RefCell<Vec<u64>>>,
    writes: usize,
}
impl Memory for Ram {
    fn base(&self) -> u64 {
        self.base
    }
    fn words(&self) -> usize {
        self.words.borrow().len()
    }
    fn read(&mut self, i: usize) -> Result<u64, Error> {
        self.words.borrow().get(i).copied().ok_or(Error::Bounds)
    }
    fn write(&mut self, i: usize, v: u64) -> Result<(), Error> {
        *self.words.borrow_mut().get_mut(i).ok_or(Error::Bounds)? = v;
        self.writes += 1;
        Ok(())
    }
    fn publish(&mut self) {}
}
fn ram(base: u64, n: usize) -> Ram {
    Ram {
        base,
        words: Rc::new(RefCell::new(vec![0; n])),
        writes: 0,
    }
}
fn claim() -> s::Arena {
    s::Arena::claim(
        Region::new(0x40080000, 0xc800000).unwrap(),
        [],
        Region::new(0x7f140000, 0xdb0000).unwrap(),
    )
    .unwrap()
}
#[test]
fn all_three_mappings_have_exact_nx_leaves_holes_and_immutable_guards() {
    let mut m = ram(s::BASE, s::WORDS);
    let words = m.words.clone();
    let mut tables = s::Tables::prepare(claim(), &mut m).unwrap();
    for output in 0..3 {
        for page in 0..1024 {
            let pte = words.borrow()[512 + output * 1024 + page];
            if page < 1000 {
                assert_eq!(
                    pte,
                    (0x7f140000 + (output as u64 * 4096000) + page as u64 * 4096)
                        | (1 << 54)
                        | 0xcd
                );
            } else {
                assert_eq!(pte, 2);
            }
        }
    }
    for i in [0, 511, 512, 1535, 1536, 2559, 2560, 3583, 3584, 4095] {
        let original = words.borrow()[i];
        words.borrow_mut()[i] ^= 64;
        let mismatch = tables.inspect().unwrap().unwrap();
        assert_eq!(mismatch.byte_offset as u64, s::BASE + i as u64 * 8);
        assert_eq!(mismatch.expected, original);
        words.borrow_mut()[i] = original;
        assert!(tables.inspect().unwrap().is_none());
    }
    assert_eq!(s::BASE + s::BYTES as u64, 0x48020000);
}
#[test]
fn foreign_claims_and_views_fail_before_any_memory_write() {
    let owner = Region::new(0x40080000, 0xc800000).unwrap();
    let frame = Region::new(0x7f140000, 0xdb0000).unwrap();
    for at in [s::BASE, s::BASE + s::BYTES as u64 - 1] {
        assert!(s::Arena::claim(owner, [Region::new(at, 1).unwrap()], frame).is_err());
    }
    assert!(s::Arena::claim(Region::new(s::BASE, 16384).unwrap(), [], frame).is_err());
    for f in [
        Region::new(0x7f140000, 8192000).unwrap(),
        Region::new(0x7f141000, 0xdb0000).unwrap(),
    ] {
        assert!(s::Arena::claim(owner, [], f).is_err());
    }
    for (base, n) in [
        (s::BASE + 4096, s::WORDS),
        (s::BASE, s::WORDS - 1),
        (s::BASE, s::WORDS + 1),
    ] {
        let mut m = ram(base, n);
        assert!(s::Tables::prepare(claim(), &mut m).is_err());
        assert_eq!(m.writes, 0);
    }
}
#[test]
fn exact_pixels_cover_both_halves_each_output_and_no_foreign_surface() {
    let mut m = ram(s::PIXEL_BASE, s::PIXEL_WORDS);
    let n = 4096000 / 8;
    for out in 0..3 {
        for i in 0..n {
            m.words.borrow_mut()[out * n + i] = s::pixel_word(7 + out as u64, i);
        }
        for full in [false, true] {
            assert!(
                s::inspect_pixels(&mut m, out, 7 + out as u64, full)
                    .unwrap()
                    .is_none()
            );
        }
        for i in [0, 399, n / 2 - 1, n / 2, n - 400, n - 1] {
            m.words.borrow_mut()[out * n + i] ^= 1;
            for full in [false, true] {
                assert_eq!(
                    s::inspect_pixels(&mut m, out, 7 + out as u64, full)
                        .unwrap()
                        .unwrap()
                        .byte_offset as u64,
                    s::PIXEL_BASE + ((out * n + i) * 8) as u64
                );
            }
            m.words.borrow_mut()[out * n + i] ^= 1;
        }
        assert!(
            s::inspect_pixels(&mut m, out, 8 + out as u64, false)
                .unwrap()
                .is_some()
        );
    }
    assert!(s::inspect_pixels(&mut m, 3, 1, false).is_err());
    m.base += 8;
    assert!(s::inspect_pixels(&mut m, 0, 1, false).is_err());
    assert_eq!(m.writes, 0);
}
