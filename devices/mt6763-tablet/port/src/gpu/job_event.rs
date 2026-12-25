//! One outstanding GPU event, published by the IRQ and consumed at boot.
//! Each IRQ owner has its own six-ticket mailbox. No MMIO, allocation or waiting.
//! Arm/retire/cancel run on the owning CPU with its IRQs masked; the IRQ never
//! resets the history. Duplicate, unsolicited and error events poison the slot.
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use super::memory::Error;

pub const MAX_EVENTS: u32 = 6;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Fragment,
    Vertex,
}
impl Slot {
    pub const fn offset(self) -> u16 {
        match self {
            Self::Fragment => 0,
            Self::Vertex => 0x80,
        }
    }
    pub const fn done(self) -> u32 {
        match self {
            Self::Fragment => 1,
            Self::Vertex => 2,
        }
    }
    pub const fn mask(self) -> u32 {
        self.done() | (self.done() << 16)
    }
}
pub struct Mailbox {
    armed: AtomicU32,
    consumed: AtomicU32,
    received: AtomicU32,
    raw: AtomicU32,
    bad: AtomicBool,
    expected: AtomicU32,
}
impl Default for Mailbox {
    fn default() -> Self {
        Self::new()
    }
}
impl Mailbox {
    pub const fn new() -> Self {
        Self {
            armed: AtomicU32::new(0),
            consumed: AtomicU32::new(0),
            received: AtomicU32::new(0),
            raw: AtomicU32::new(0),
            bad: AtomicBool::new(false),
            expected: AtomicU32::new(1),
        }
    }
    pub fn arm(&self) -> Result<u32, Error> {
        self.arm_slot(Slot::Fragment)
    }
    pub fn arm_slot(&self, slot: Slot) -> Result<u32, Error> {
        let consumed = self.consumed.load(Ordering::Acquire);
        if self.bad.load(Ordering::Acquire)
            || consumed >= MAX_EVENTS
            || self.armed.load(Ordering::Acquire) != 0
            || self.received.load(Ordering::Acquire) != consumed
        {
            return Err(Error::Precondition);
        }
        let ticket = consumed + 1;
        self.expected.store(slot.done(), Ordering::Relaxed);
        self.armed.store(ticket, Ordering::Release);
        Ok(ticket)
    }
    /// Source is masked before this call. The peripheral DONE latch is retained
    /// until the DMA owner independently verifies idle state and acknowledges it.
    pub fn interrupt(&self, raw: u32) {
        let count = self.received.load(Ordering::Relaxed);
        let armed = self.armed.load(Ordering::Acquire);
        if raw != self.expected.load(Ordering::Relaxed)
            || count >= MAX_EVENTS
            || armed == 0
            || armed != count + 1
        {
            self.bad.store(true, Ordering::Relaxed);
        }
        self.raw.store(raw, Ordering::Relaxed);
        // Saturate rather than wrap even under an erroneous interrupt storm.
        self.received
            .store(count.saturating_add(1), Ordering::Release);
    }
    pub fn ready(&self, ticket: u32) -> Result<bool, Error> {
        let count = self.received.load(Ordering::Acquire);
        if self.bad.load(Ordering::Acquire) || count > ticket {
            return Err(Error::Fault);
        }
        if ticket == 0 || self.armed.load(Ordering::Acquire) != ticket {
            return Err(Error::Precondition);
        }
        Ok(count == ticket
            && self.raw.load(Ordering::Relaxed) == self.expected.load(Ordering::Relaxed))
    }
    pub fn retire(&self, ticket: u32) -> Result<(), Error> {
        if !self.ready(ticket)? {
            return Err(Error::Precondition);
        }
        self.consumed.store(ticket, Ordering::Relaxed);
        self.armed.store(0, Ordering::Release);
        Ok(())
    }
    pub fn cancel(&self) {
        // A canceled outstanding event may still arrive. Never reuse its ticket
        // in another submission; cancel after a completed retirement is harmless.
        if self.armed.swap(0, Ordering::AcqRel) != 0 {
            self.bad.store(true, Ordering::Release);
        }
    }
    pub fn received(&self) -> u32 {
        self.received.load(Ordering::Acquire)
    }
    pub fn raw(&self) -> u32 {
        self.raw.load(Ordering::Acquire)
    }
    pub fn failed(&self) -> bool {
        self.bad.load(Ordering::Acquire)
    }
}
