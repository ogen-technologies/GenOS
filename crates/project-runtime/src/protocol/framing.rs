//! Bounded incremental message framing; explicit consumption preserves backpressure.
use gen_studio::{Error, Framing, Result};
pub const MESSAGE_BYTES: usize = 16 * 1024;
pub struct Frames {
    framing: Framing,
    bytes: alloc::vec::Vec<u8>,
}
impl Frames {
    pub fn new(framing: Framing) -> Result<Self> {
        if matches!(
            framing,
            Framing::Fixed(0)
                | Framing::LengthPrefixed {
                    bytes: 0 | 3 | 5..=255,
                    ..
                }
        ) {
            return Err(Error::Invalid);
        }
        if matches!(framing,Framing::Fixed(n) if usize::from(n)>MESSAGE_BYTES) {
            return Err(Error::Capacity);
        }
        let mut bytes = alloc::vec::Vec::new();
        bytes
            .try_reserve_exact(MESSAGE_BYTES + 4)
            .map_err(|_| Error::Capacity)?;
        Ok(Self { framing, bytes })
    }
    pub fn push(&mut self, bytes: &[u8]) -> Result<()> {
        if self
            .bytes
            .len()
            .checked_add(bytes.len())
            .is_none_or(|n| n > MESSAGE_BYTES + 4)
        {
            return Err(Error::Capacity);
        }
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }
    /// Borrow a complete frame; consumption is explicit so caller backpressure
    /// never discards a command or returns a dangling reference.
    pub fn peek(&self) -> Result<Option<&[u8]>> {
        let (prefix, len) = match self.framing {
            Framing::Fixed(n) => (0, usize::from(n)),
            Framing::Delimited(byte) => {
                return match self.bytes.iter().position(|b| *b == byte) {
                    Some(n) if n <= MESSAGE_BYTES => Ok(Some(&self.bytes[..n])),
                    Some(_) => Err(Error::Capacity),
                    None if self.bytes.len() > MESSAGE_BYTES => Err(Error::Capacity),
                    None => Ok(None),
                };
            }
            Framing::LengthPrefixed {
                bytes,
                little_endian,
            } => {
                let n = usize::from(bytes);
                if self.bytes.len() < n {
                    return Ok(None);
                }
                let mut length = 0u32;
                for i in 0..n {
                    let at = if little_endian { n - 1 - i } else { i };
                    length = (length << 8) | u32::from(self.bytes[at]);
                }
                (n, length as usize)
            }
        };
        if len == 0 || len > MESSAGE_BYTES {
            return Err(Error::Capacity);
        }
        Ok(self.bytes.get(prefix..prefix + len))
    }
    pub fn consume(&mut self) -> Result<()> {
        use zeroize::Zeroize;
        let len = self.peek()?.ok_or(Error::Busy)?.len();
        let prefix = match self.framing {
            Framing::Delimited(_) => 1,
            Framing::Fixed(_) => 0,
            Framing::LengthPrefixed { bytes, .. } => usize::from(bytes),
        };
        let end = len + prefix;
        let old = self.bytes.len();
        let retained = old - end;
        self.bytes.copy_within(end..old, 0);
        self.bytes[retained..old].zeroize();
        self.bytes.truncate(retained);
        Ok(())
    }
    pub fn buffered(&self) -> usize {
        self.bytes.len()
    }
    pub fn capacity_left(&self) -> usize {
        MESSAGE_BYTES + 4 - self.bytes.len()
    }
    pub fn clear(&mut self) {
        use zeroize::Zeroize;
        self.bytes.zeroize();
    }
}
impl Drop for Frames {
    fn drop(&mut self) {
        self.clear();
    }
}
