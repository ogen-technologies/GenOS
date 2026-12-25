//! Bounded surface ownership with atomic publication and security-aware keys.
use crate::*;
use zeroize::Zeroize;
pub const GEOMETRY_BYTES: usize = 2 * 1024 * 1024;
pub const CPU_BYTES: usize = 512 * 1024;
pub const GPU_BYTES: usize = 4 * 1024 * 1024;
pub const ENTRY_LIMIT: usize = 16;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Key {
    pub owner: [u8; 32],
    pub asset: u16,
    pub revision: u64,
    pub width: u16,
    pub height: u16,
    pub scale: u16,
    pub theme: u32,
    pub contrast: bool,
    pub profile: u8,
    pub epoch: u64,
    pub frame: u64,
}
#[derive(Clone, Copy)]
struct Entry {
    key: Key,
    start: usize,
    len: usize,
    age: u64,
}
/// A caller-supplied 512 KiB arena. No lazy allocation during a redraw.
pub struct Cache<'a> {
    pixels: &'a mut [u32],
    entries: [Option<Entry>; ENTRY_LIMIT],
    clock: u64,
}
impl<'a> Cache<'a> {
    pub fn new(pixels: &'a mut [u32]) -> Result<Self, Error> {
        if pixels.len() * 4 > CPU_BYTES {
            return Err(Error::Capacity);
        }
        pixels.fill(0);
        Ok(Self {
            pixels,
            entries: [None; ENTRY_LIMIT],
            clock: 0,
        })
    }
    pub fn get(&mut self, key: Key) -> Option<&[u32]> {
        let e = self.entries.iter_mut().flatten().find(|e| e.key == key)?;
        self.clock = self.clock.saturating_add(1);
        e.age = self.clock;
        Some(&self.pixels[e.start..e.start + e.len])
    }
    /// Render into a vacant range; the previous cache is never exposed half-written.
    pub fn prepare(
        &mut self,
        key: Key,
        d: &Document,
        scratch: &mut raster::Scratch,
        options: raster::Options,
    ) -> Result<raster::Stats, Error> {
        let len = usize::from(key.width) * usize::from(key.height);
        if len == 0 || len > self.pixels.len() {
            return Err(Error::Capacity);
        }
        if self.entries.iter().flatten().any(|e| e.key == key) {
            return Ok(raster::Stats::default());
        }
        let (slot, start) = loop {
            if let Some(slot) = self.entries.iter().position(Option::is_none) {
                let mut start = 0usize;
                let mut ranges = [(usize::MAX, 0); ENTRY_LIMIT];
                for (i, e) in self.entries.iter().flatten().enumerate() {
                    ranges[i] = (e.start, e.len);
                }
                ranges.sort_unstable();
                let mut found = None;
                for (at, n) in ranges {
                    if start
                        .checked_add(len)
                        .is_some_and(|end| end <= at.min(self.pixels.len()))
                    {
                        found = Some(start);
                        break;
                    }
                    if at != usize::MAX {
                        start = at + n;
                    }
                }
                if let Some(start) = found {
                    break (slot, start);
                }
            }
            let oldest = self
                .entries
                .iter()
                .enumerate()
                .filter_map(|(i, e)| e.map(|e| (i, e.age)))
                .min_by_key(|(_, age)| *age)
                .map(|(i, _)| i)
                .ok_or(Error::Capacity)?;
            self.erase(oldest);
        };
        let output = &mut self.pixels[start..start + len];
        let result = raster::render(
            d,
            usize::from(key.width),
            usize::from(key.height),
            output,
            scratch,
            options,
        );
        match result {
            Ok(stats) => {
                self.clock = self.clock.saturating_add(1);
                self.entries[slot] = Some(Entry {
                    key,
                    start,
                    len,
                    age: self.clock,
                });
                Ok(stats)
            }
            Err(e) => {
                output.fill(0);
                Err(e)
            }
        }
    }
    fn erase(&mut self, i: usize) {
        if let Some(e) = self.entries[i].take() {
            self.pixels[e.start..e.start + e.len].zeroize();
        }
    }
    /// Epoch zero is reserved for immutable, public system geometry.
    pub fn invalidate_private(&mut self, epoch: u64) {
        for i in 0..ENTRY_LIMIT {
            if self.entries[i].is_some_and(|e| e.key.epoch != 0 && e.key.epoch != epoch) {
                self.erase(i);
            }
        }
    }
    pub fn revoke(&mut self, owner: [u8; 32]) {
        for i in 0..ENTRY_LIMIT {
            if self.entries[i].is_some_and(|e| e.key.owner == owner) {
                self.erase(i);
            }
        }
    }
    pub fn clear(&mut self) {
        self.entries.fill(None);
        self.pixels.zeroize();
    }
}
impl Drop for Cache<'_> {
    fn drop(&mut self) {
        self.clear();
    }
}
