//! Validated, allocation-free A8 run stream for immutable system atlases.
//! Each record is a nonzero little-endian u16 length followed by its alpha.
use crate::GraphicsError;
#[derive(Clone)]
pub struct Runs<'a> {
    bytes: &'a [u8],
    at: usize,
    left: u16,
    value: u8,
    remaining: usize,
}
impl<'a> Runs<'a> {
    pub fn new(bytes: &'a [u8], pixels: usize) -> Result<Self, GraphicsError> {
        if !bytes.len().is_multiple_of(3) || pixels == 0 {
            return Err(GraphicsError::Invalid);
        }
        let mut sum = 0usize;
        for record in bytes.chunks_exact(3) {
            let count = usize::from(u16::from_le_bytes([record[0], record[1]]));
            if count == 0 {
                return Err(GraphicsError::Invalid);
            }
            sum = sum
                .checked_add(count)
                .filter(|n| *n <= pixels)
                .ok_or(GraphicsError::Invalid)?;
        }
        if sum != pixels {
            return Err(GraphicsError::Invalid);
        }
        Ok(Self {
            bytes,
            at: 0,
            left: 0,
            value: 0,
            remaining: pixels,
        })
    }
    pub fn next_alpha(&mut self) -> Option<u8> {
        if self.remaining == 0 {
            return None;
        }
        if self.left == 0 {
            self.left = u16::from_le_bytes([self.bytes[self.at], self.bytes[self.at + 1]]);
            self.value = self.bytes[self.at + 2];
            self.at += 3;
        }
        self.left -= 1;
        self.remaining -= 1;
        Some(self.value)
    }
    pub fn fill(&mut self, row: &mut [u8]) -> Result<(), GraphicsError> {
        if row.len() > self.remaining {
            return Err(GraphicsError::Invalid);
        }
        for v in row {
            *v = self.next_alpha().ok_or(GraphicsError::Invalid)?;
        }
        Ok(())
    }
}
