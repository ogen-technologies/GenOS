use ogen_t40_port::gpu::memory::{Error, Register, Registers};
use std::collections::BTreeMap;

#[derive(Default)]
pub struct Bus {
    pub words: BTreeMap<u16, u32>,
    pub writes: Vec<(u16, u32)>,
    pub reads: usize,
    pub fail: Option<usize>,
    pub fail_before: bool,
    pub ignore: Option<usize>,
}
impl Registers for Bus {
    fn read(&mut self, reg: Register) -> Result<u32, Error> {
        self.reads += 1;
        Ok(*self.words.get(&reg.offset()).unwrap_or(&0))
    }
    fn write(&mut self, reg: Register, value: u32) -> Result<(), Error> {
        assert!(
            reg.permits_dma_write(value)
                || reg.permits_vertex_write(value)
                || reg.permits_raster_write(value)
        );
        let r = reg.offset();
        self.writes.push((r, value));
        let failed = self.fail == Some(self.writes.len());
        if failed && self.fail_before {
            return Err(Error::Transport);
        }
        if self.ignore != Some(self.writes.len()) {
            if r == 0x1004 {
                *self.words.entry(0x1000).or_default() &= !value;
            } else {
                self.words.insert(r, value);
            }
        }
        if failed {
            Err(Error::Transport)
        } else {
            Ok(())
        }
    }
}
