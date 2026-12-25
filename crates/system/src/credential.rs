use crate::Error;
use zeroize::Zeroize;
mod pattern;
pub use pattern::Pattern;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(u8)]
pub enum Method {
    #[default]
    Passphrase = 0,
    Pin = 1,
    // Value 2 is retired. Never reuse a persisted authentication identifier.
    Pattern = 3,
}
impl Method {
    pub fn decode(value: u8) -> Result<Self, Error> {
        match value {
            0 => Ok(Self::Passphrase),
            1 => Ok(Self::Pin),
            3 => Ok(Self::Pattern),
            _ => Err(Error::Invalid),
        }
    }
    pub fn validate(self, input: &[u8]) -> Result<(), Error> {
        let valid = match self {
            Self::Passphrase => (12..=128).contains(&input.len()),
            Self::Pin => (8..=12).contains(&input.len()) && input.iter().all(u8::is_ascii_digit),
            Self::Pattern => Pattern::valid(input),
        };
        if valid { Ok(()) } else { Err(Error::Invalid) }
    }
}

/// Neither Copy, Clone nor Debug: credentials never enter public projections.
pub type Secret = SecretBuffer<128>;
pub struct SecretBuffer<const N: usize> {
    bytes: [u8; N],
    len: usize,
}
impl<const N: usize> Default for SecretBuffer<N> {
    fn default() -> Self {
        Self::new()
    }
}
impl<const N: usize> SecretBuffer<N> {
    pub const fn new() -> Self {
        Self {
            bytes: [0; N],
            len: 0,
        }
    }
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
    pub fn as_mut_bytes(&mut self) -> &mut [u8] {
        &mut self.bytes[..self.len]
    }
    pub fn push(&mut self, byte: u8) -> Result<(), Error> {
        if self.len == self.bytes.len() {
            return Err(Error::Capacity);
        }
        self.bytes[self.len] = byte;
        self.len += 1;
        Ok(())
    }
    /// Insert a complete UTF-8 scalar, or leave the secret unchanged.
    pub fn push_char(&mut self, value: char) -> Result<(), Error> {
        let mut encoded = [0; 4];
        let bytes = value.encode_utf8(&mut encoded).as_bytes();
        let result = if bytes.len() > self.bytes.len() - self.len {
            Err(Error::Capacity)
        } else {
            self.bytes[self.len..self.len + bytes.len()].copy_from_slice(bytes);
            self.len += bytes.len();
            Ok(())
        };
        encoded.zeroize();
        result
    }
    pub fn pop_char(&mut self) {
        if self.len == 0 {
            return;
        }
        let mut start = self.len - 1;
        while start > 0 && self.bytes[start] & 0xc0 == 0x80 {
            start -= 1;
        }
        self.bytes[start..self.len].zeroize();
        self.len = start;
    }
    pub fn pop(&mut self) {
        if self.len > 0 {
            self.len -= 1;
            self.bytes[self.len].zeroize();
        }
    }
    pub fn clear(&mut self) {
        self.bytes.zeroize();
        self.len = 0;
    }
    pub fn take(&mut self) -> Self {
        core::mem::take(self)
    }
    pub fn matches(&self, other: &Self) -> bool {
        let mut diff = self.len ^ other.len;
        for i in 0..N {
            diff |= usize::from(self.bytes[i] ^ other.bytes[i]);
        }
        diff == 0
    }
}
impl<const N: usize> Drop for SecretBuffer<N> {
    fn drop(&mut self) {
        self.bytes.zeroize();
        self.len.zeroize();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_secret_buffers_preserve_legacy_capacity_and_erase_vacated_bytes() {
        assert_eq!(
            core::mem::size_of::<Secret>(),
            core::mem::size_of::<SecretBuffer<128>>()
        );
        let mut value = SecretBuffer::<5>::new();
        value.push_char('é').unwrap();
        value.push_char('界').unwrap();
        assert_eq!(value.push_char('x'), Err(Error::Capacity));
        value.pop_char();
        assert_eq!(value.as_bytes(), "é".as_bytes());
        assert!(value.bytes[2..].iter().all(|b| *b == 0));
        let moved = value.take();
        assert!(value.bytes.iter().all(|b| *b == 0));
        assert_eq!(moved.as_bytes(), "é".as_bytes());
        value.push_char('x').unwrap();
        value.clear();
        assert!(value.bytes.iter().all(|b| *b == 0));
    }
}
