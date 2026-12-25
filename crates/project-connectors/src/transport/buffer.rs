use super::{Error, MESSAGE_BYTES, Result};
use alloc::{collections::VecDeque, vec::Vec};
use zeroize::{Zeroize, Zeroizing};
pub(crate) struct Packet {
    pub bytes: Zeroizing<Vec<u8>>,
    pub effect: bool,
    pub complete: bool,
}
pub(crate) struct Queue {
    packets: VecDeque<Packet>,
    offset: usize,
}
impl Queue {
    pub fn new() -> Self {
        Self {
            packets: VecDeque::new(),
            offset: 0,
        }
    }
    pub fn push(&mut self, bytes: Vec<u8>, effect: bool, complete: bool) -> Result<()> {
        let bytes = Zeroizing::new(bytes);
        if bytes.len() > MESSAGE_BYTES + 4096 || self.packets.len() == 4 {
            return Err(Error::Capacity);
        }
        self.packets.push_back(Packet {
            bytes,
            effect,
            complete,
        });
        Ok(())
    }
    pub fn front(&self) -> Option<(&[u8], bool)> {
        self.packets
            .front()
            .map(|p| (&p.bytes[self.offset..], p.effect))
    }
    pub fn sent(&mut self, n: usize) -> Result<bool> {
        let p = self.packets.front_mut().ok_or(Error::Protocol)?;
        if n == 0 || n > p.bytes.len() - self.offset {
            return Err(Error::Protocol);
        }
        p.bytes[self.offset..self.offset + n].zeroize();
        self.offset += n;
        if self.offset == p.bytes.len() {
            let p = self.packets.pop_front().ok_or(Error::Protocol)?;
            self.offset = 0;
            return Ok(p.complete);
        }
        Ok(false)
    }
    pub fn empty(&self) -> bool {
        self.packets.is_empty()
    }
}
pub(crate) fn append(buffer: &mut Zeroizing<Vec<u8>>, bytes: &[u8], limit: usize) -> Result<()> {
    if buffer
        .len()
        .checked_add(bytes.len())
        .is_none_or(|n| n > limit)
    {
        return Err(Error::Capacity);
    }
    buffer.extend_from_slice(bytes);
    Ok(())
}
pub(crate) fn consume(buffer: &mut Vec<u8>, n: usize) {
    let old = buffer.len();
    buffer.copy_within(n..old, 0);
    buffer[old - n..old].zeroize();
    buffer.truncate(old - n);
}
