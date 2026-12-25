//! Fixed scratch for public metadata; formatting never allocates during paint.
use core::fmt::{self, Write};
pub(crate) struct Label {
    bytes: [u8; 96],
    len: usize,
}
impl Label {
    pub fn new() -> Self {
        Self {
            bytes: [0; 96],
            len: 0,
        }
    }
    pub fn text(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.len]).unwrap_or("")
    }
    pub fn format(&mut self, args: fmt::Arguments<'_>) {
        let _ = self.write_fmt(args);
    }
    pub fn hex(&mut self, bytes: &[u8]) {
        for byte in bytes {
            let _ = write!(self, "{byte:02x}");
        }
    }
}
impl Write for Label {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let mut n = text.len().min(self.bytes.len() - self.len);
        while !text.is_char_boundary(n) {
            n -= 1;
        }
        self.bytes[self.len..self.len + n].copy_from_slice(&text.as_bytes()[..n]);
        self.len += n;
        Ok(())
    }
}
