//! Bounded, allocation-free actor queue. Synchronization belongs to the host
//! scheduler; this type exposes no shared mutable access.
pub mod pointer;
pub struct Queue<T, const N: usize> {
    entries: [Option<T>; N],
    head: usize,
    len: usize,
}
impl<T, const N: usize> Default for Queue<T, N> {
    fn default() -> Self {
        Self::new()
    }
}
impl<T, const N: usize> Queue<T, N> {
    pub const fn new() -> Self {
        assert!(N > 0);
        Self {
            entries: [const { None }; N],
            head: 0,
            len: 0,
        }
    }
    pub fn push(&mut self, value: T) -> Result<(), T> {
        if self.len == N {
            return Err(value);
        }
        self.entries[(self.head + self.len) % N] = Some(value);
        self.len += 1;
        Ok(())
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn front(&self) -> Option<&T> {
        self.entries[self.head].as_ref()
    }
    pub fn back_mut(&mut self) -> Option<&mut T> {
        if self.len == 0 {
            None
        } else {
            self.entries[(self.head + self.len - 1) % N].as_mut()
        }
    }
    /// Borrow queued values in FIFO order, without allocation or consumption.
    pub fn iter(&self) -> impl Iterator<Item = &T> {
        (0..self.len).filter_map(|offset| self.entries[(self.head + offset) % N].as_ref())
    }
    pub fn pop(&mut self) -> Option<T> {
        if self.len == 0 {
            return None;
        }
        let value = self.entries[self.head].take();
        self.head = (self.head + 1) % N;
        self.len -= 1;
        value
    }
}
