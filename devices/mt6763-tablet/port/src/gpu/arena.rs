//! Fixed, private diagnostic reservation. No application or framebuffer page.
//! This proves bounds/contents, never the physical GPU's enforcement of them.
use gen_boot::Region;
pub const BASE: u64 = 0x48000000;
pub const BYTES: usize = 16 * 1024;
pub const WORDS: usize = BYTES / 8;
pub const ROOT_OFFSET: usize = 4096;
pub const ROOT_BYTES: usize = 4096;
pub const INVALID: u64 = 2; // selected legacy ABI, NOT the AArch64 invalid PTE
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Bounds,
    Conflict,
    Transport,
    Changed,
}
pub struct Arena {
    _private: (),
}
impl Arena {
    /// The BSP supplies the actual firmware-owned reservation and every live
    /// claim. This constructor does not turn an alloc-ranges hint into ownership.
    pub fn claim(owner: Region, occupied: impl IntoIterator<Item = Region>) -> Result<Self, Error> {
        validate_claim(owner, occupied, BASE, BYTES)?;
        Ok(Self { _private: () })
    }
}
pub(super) fn validate_claim(
    owner: Region,
    occupied: impl IntoIterator<Item = Region>,
    base: u64,
    bytes: usize,
) -> Result<(), Error> {
    let region = Region::new(base, bytes as u64).map_err(|_| Error::Bounds)?;
    if !owner.contains(region) {
        return Err(Error::Bounds);
    }
    for r in occupied {
        let end = r
            .start
            .checked_add(r.size)
            .filter(|_| r.size != 0)
            .ok_or(Error::Bounds)?;
        if r.start < base + bytes as u64 && base < end {
            return Err(Error::Conflict);
        }
    }
    Ok(())
}
/// The trusted adapter must provide volatile access to this exclusive NC
/// mapping. No shared Rust slice may alias memory potentially read by a device.
pub trait Memory {
    fn base(&self) -> u64;
    fn words(&self) -> usize;
    fn read(&mut self, index: usize) -> Result<u64, Error>;
    fn write(&mut self, index: usize, value: u64) -> Result<(), Error>;
    fn publish(&mut self);
}
pub struct EmptyRoot<'a, M: Memory> {
    memory: &'a mut M,
}
impl<'a, M: Memory> EmptyRoot<'a, M> {
    pub fn prepare(_arena: Arena, memory: &'a mut M) -> Result<Self, Error> {
        if memory.base() != BASE || memory.words() != WORDS {
            return Err(Error::Bounds);
        }
        for index in 0..WORDS {
            memory.write(index, expected(index))?;
        }
        memory.publish();
        let mut root = Self { memory };
        root.verify()?;
        Ok(root)
    }
    pub fn address(&self) -> u64 {
        BASE + ROOT_OFFSET as u64
    }
    /// All 512 descriptors must stay invalid; three surrounding pages retain
    /// distinct numeric sentinels. No allocation, secret, leaf or page pointer.
    pub fn verify(&mut self) -> Result<(), Error> {
        self.memory.publish();
        for index in 0..WORDS {
            if self.memory.read(index)? != expected(index) {
                return Err(Error::Changed);
            }
        }
        Ok(())
    }
    // No Drop wipe/release: an uncertain GPU retains this reservation until
    // the already-armed reset, even when the CPU's Rust borrow ends.
}
fn expected(index: usize) -> u64 {
    if (ROOT_OFFSET / 8..(ROOT_OFFSET + ROOT_BYTES) / 8).contains(&index) {
        INVALID
    } else {
        0x4f47454e_47554152 ^ index as u64
    }
}
