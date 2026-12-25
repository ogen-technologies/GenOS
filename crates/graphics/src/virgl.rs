//! Checked VirGL wire encoder. No host pointers or arbitrary application shaders.
use crate::GraphicsError;
pub struct Encoder<'a> {
    words: &'a mut [u32],
    len: usize,
}

/// A bounded, write-only tail. The encoder publishes it only when every word
/// has been written successfully; stale arena contents cannot become payload.
pub struct Payload<'a> {
    words: &'a mut [u32],
    len: usize,
}
impl Payload<'_> {
    pub fn extend(&mut self, words: &[u32]) -> Result<(), GraphicsError> {
        let end = self
            .len
            .checked_add(words.len())
            .ok_or(GraphicsError::Capacity)?;
        let destination = self
            .words
            .get_mut(self.len..end)
            .ok_or(GraphicsError::Capacity)?;
        destination.copy_from_slice(words);
        self.len = end;
        Ok(())
    }
}

impl<'a> Encoder<'a> {
    pub fn new(words: &'a mut [u32]) -> Self {
        Self { words, len: 0 }
    }
    pub fn command(
        &mut self,
        opcode: u8,
        object: u8,
        payload: &[u32],
    ) -> Result<(), GraphicsError> {
        let end = self
            .len
            .checked_add(payload.len() + 1)
            .ok_or(GraphicsError::Capacity)?;
        if payload.len() > u16::MAX as usize || end > self.words.len() {
            return Err(GraphicsError::Capacity);
        }
        self.words[self.len] =
            u32::from(opcode) | (u32::from(object) << 8) | ((payload.len() as u32) << 16);
        self.words[self.len + 1..end].copy_from_slice(payload);
        self.len = end;
        Ok(())
    }
    pub fn words(&self) -> &[u32] {
        &self.words[..self.len]
    }
    pub fn command_parts(
        &mut self,
        opcode: u8,
        object: u8,
        head: &[u32],
        tail: &[u32],
    ) -> Result<(), GraphicsError> {
        let length = head
            .len()
            .checked_add(tail.len())
            .ok_or(GraphicsError::Capacity)?;
        let end = self
            .len
            .checked_add(length + 1)
            .ok_or(GraphicsError::Capacity)?;
        if length > u16::MAX as usize || end > self.words.len() {
            return Err(GraphicsError::Capacity);
        }
        self.words[self.len] =
            u32::from(opcode) | (u32::from(object) << 8) | ((length as u32) << 16);
        self.words[self.len + 1..self.len + 1 + head.len()].copy_from_slice(head);
        self.words[self.len + 1 + head.len()..end].copy_from_slice(tail);
        self.len = end;
        Ok(())
    }

    /// Encode directly into the wire arena without a temporary batch. Failure
    /// leaves the published prefix unchanged, including partial/short writes.
    pub fn command_generated(
        &mut self,
        opcode: u8,
        object: u8,
        head: &[u32],
        tail_words: usize,
        generate: impl FnOnce(&mut Payload<'_>) -> Result<(), GraphicsError>,
    ) -> Result<(), GraphicsError> {
        let length = head
            .len()
            .checked_add(tail_words)
            .ok_or(GraphicsError::Capacity)?;
        let end = self
            .len
            .checked_add(1)
            .and_then(|n| n.checked_add(length))
            .ok_or(GraphicsError::Capacity)?;
        if length > u16::MAX as usize || end > self.words.len() {
            return Err(GraphicsError::Capacity);
        }
        let tail = self.len + 1 + head.len();
        let mut payload = Payload {
            words: &mut self.words[tail..end],
            len: 0,
        };
        generate(&mut payload)?;
        if payload.len != tail_words {
            return Err(GraphicsError::Invalid);
        }
        self.words[self.len] =
            u32::from(opcode) | (u32::from(object) << 8) | ((length as u32) << 16);
        self.words[self.len + 1..tail].copy_from_slice(head);
        self.len = end;
        Ok(())
    }
}
