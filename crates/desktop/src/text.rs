//! Bounded UTF-8 editing shared by trusted text fields. No allocation or history.
use zeroize::Zeroize;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TextBuffer<const N: usize> {
    bytes: [u8; N],
    len: usize,
    cursor: usize,
}
impl<const N: usize> Default for TextBuffer<N> {
    fn default() -> Self {
        Self::new()
    }
}
impl<const N: usize> TextBuffer<N> {
    pub const fn new() -> Self {
        Self {
            bytes: [0; N],
            len: 0,
            cursor: 0,
        }
    }
    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.len]).unwrap_or("")
    }
    pub fn cursor(&self) -> usize {
        self.cursor
    }
    pub fn set_cursor(&mut self, offset: usize) -> bool {
        if offset > self.len || !self.as_str().is_char_boundary(offset) {
            return false;
        }
        self.cursor = offset;
        true
    }
    pub fn move_cursor(&mut self, steps: i32) {
        for _ in 0..steps.unsigned_abs().min(N as u32) {
            self.cursor = if steps < 0 {
                self.as_str()[..self.cursor]
                    .char_indices()
                    .next_back()
                    .map_or(0, |(i, _)| i)
            } else {
                self.cursor
                    + self.as_str()[self.cursor..]
                        .chars()
                        .next()
                        .map_or(0, char::len_utf8)
            };
        }
    }
    pub fn insert(&mut self, c: char) -> bool {
        // Reject control and invisible direction/format characters in single-line input.
        if c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
            || c.len_utf8() > N.saturating_sub(self.len)
        {
            return false;
        }
        let width = c.len_utf8();
        self.bytes
            .copy_within(self.cursor..self.len, self.cursor + width);
        let mut encoded = [0; 4];
        self.bytes[self.cursor..self.cursor + width]
            .copy_from_slice(c.encode_utf8(&mut encoded).as_bytes());
        self.len += width;
        self.cursor += width;
        true
    }
    pub fn delete_backward(&mut self) {
        let end = self.cursor;
        self.move_cursor(-1);
        let width = end - self.cursor;
        self.bytes.copy_within(end..self.len, self.cursor);
        self.bytes[self.len - width..self.len].fill(0);
        self.len -= width;
    }
    /// Append compatibility for domain callers that construct a query.
    pub fn push(&mut self, c: char) -> bool {
        let before = self.cursor;
        self.cursor = self.len;
        if self.insert(c) {
            true
        } else {
            self.cursor = before;
            false
        }
    }
    pub fn pop(&mut self) {
        self.cursor = self.len;
        self.delete_backward();
    }
    pub fn clear(&mut self) {
        self.bytes.zeroize();
        self.len = 0;
        self.cursor = 0;
    }
}
