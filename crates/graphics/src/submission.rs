//! Ownership of three scanout surfaces; rendering and display release are distinct.
use crate::{FrameToken, GraphicsError as Error};

pub const OUTPUTS: usize = 3;
pub const ALL_OUTPUTS: u8 = (1 << OUTPUTS) - 1;
pub const IN_FLIGHT: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameLease {
    pub token: FrameToken,
    pub output: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanoutEvent {
    None,
    /// An obsolete frame never reached accepted scanout. The backend has
    /// retired all DMA and display readers that could still reference it.
    Discarded,
    /// Ordered switch acknowledged. Previous surfaces are no longer read.
    /// This is not a physical presentation timestamp (e.g. VirtIO SET_SCANOUT).
    Accepted,
    /// The physical display latched this surface at the given monotonic time.
    Presented {
        at_us: u64,
    },
}
#[derive(Clone, Copy, Debug)]
pub struct FrameEvent {
    pub token: FrameToken,
    pub rendered: bool,
    pub scanout: ScanoutEvent,
}
#[derive(Clone, Copy)]
struct Slot {
    lease: FrameLease,
    published: bool,
    rendered: bool,
    accepted: bool,
    released: bool,
    reported: bool,
}
pub struct FrameQueue {
    slots: [Option<Slot>; OUTPUTS],
    sequence: u64,
    generation: u64,
    epoch: u64,
    latest_accepted: u64,
    pub last_presented_us: Option<u64>,
}
impl FrameQueue {
    pub const fn new(generation: u64) -> Self {
        Self {
            slots: [None; OUTPUTS],
            sequence: 0,
            generation,
            epoch: 0,
            latest_accepted: 0,
            last_presented_us: None,
        }
    }
    pub fn available(&self) -> bool {
        self.available_in(ALL_OUTPUTS)
    }
    /// Additional exclusions from the physical presenter (for example the
    /// firmware's boot cover). This never releases a queue-owned surface.
    pub fn available_in(&self, writable: u8) -> bool {
        self.generation != 0
            && writable & !ALL_OUTPUTS == 0
            && self.slots.iter().flatten().filter(|s| !s.reported).count() < IN_FLIGHT
            && self
                .slots
                .iter()
                .enumerate()
                .any(|(i, slot)| writable & (1 << i) != 0 && slot.is_none())
    }
    pub fn reserve(&mut self, epoch: u64) -> Result<FrameLease, Error> {
        self.reserve_in(epoch, ALL_OUTPUTS)
    }
    pub fn reserve_in(&mut self, epoch: u64, writable: u8) -> Result<FrameLease, Error> {
        if epoch != self.epoch || writable & !ALL_OUTPUTS != 0 {
            return Err(Error::Invalid);
        }
        if !self.available_in(writable) {
            return Err(Error::Busy);
        }
        let output = self
            .slots
            .iter()
            .enumerate()
            .find_map(|(i, slot)| (writable & (1 << i) != 0 && slot.is_none()).then_some(i))
            .ok_or(Error::Busy)?;
        self.sequence = self.sequence.checked_add(1).ok_or(Error::DeviceLost)?;
        let lease = FrameLease {
            output,
            token: FrameToken {
                sequence: self.sequence,
                epoch,
                generation: self.generation,
            },
        };
        self.slots[output] = Some(Slot {
            lease,
            published: false,
            rendered: false,
            accepted: false,
            released: false,
            reported: false,
        });
        Ok(lease)
    }
    pub fn publish(&mut self, lease: FrameLease) -> Result<(), Error> {
        let slot = self.slot(lease)?;
        if slot.published {
            return Err(Error::Invalid);
        }
        slot.published = true;
        Ok(())
    }
    pub fn cancel(&mut self, lease: FrameLease) -> Result<(), Error> {
        if self.slot(lease)?.published {
            return Err(Error::Invalid);
        }
        self.slots[lease.output] = None;
        Ok(())
    }
    fn slot(&mut self, lease: FrameLease) -> Result<&mut Slot, Error> {
        self.slots
            .get_mut(lease.output)
            .and_then(Option::as_mut)
            .filter(|s| s.lease == lease)
            .ok_or(Error::Invalid)
    }
    pub fn event(&mut self, event: FrameEvent) -> Result<(), Error> {
        if event.token.generation != self.generation {
            return Err(Error::Invalid);
        }
        let index = self
            .slots
            .iter()
            .position(|s| s.is_some_and(|s| s.published && s.lease.token == event.token))
            .ok_or(Error::Invalid)?;
        if event.scanout == ScanoutEvent::Discarded {
            let slot = self.slots[index].as_ref().ok_or(Error::Invalid)?;
            if !event.rendered || slot.accepted || event.token.epoch >= self.epoch {
                return Err(Error::Invalid);
            }
            self.slots[index] = None;
            return Ok(());
        }
        let accepted = event.scanout != ScanoutEvent::None;
        if !event.rendered && !accepted {
            return Err(Error::Invalid);
        }
        // Validate the entire event before it can release any output.
        let presented = if let ScanoutEvent::Presented { at_us } = event.scanout {
            if self.last_presented_us.is_some_and(|last| at_us < last) {
                return Err(Error::Invalid);
            }
            Some(at_us)
        } else {
            None
        };
        let slot = self.slots[index].as_mut().ok_or(Error::Invalid)?;
        slot.rendered |= event.rendered;
        slot.accepted |= accepted;
        if accepted && event.token.sequence > self.latest_accepted {
            self.latest_accepted = event.token.sequence;
        }
        if let Some(at_us) = presented {
            self.last_presented_us = Some(at_us);
        }
        // A later ordered switch releases earlier outputs even if its
        // completion arrives first. Rendering must still finish before reuse.
        for slot in self.slots.iter_mut().flatten() {
            slot.released |= slot.lease.token.sequence < self.latest_accepted;
        }
        self.reclaim();
        Ok(())
    }
    pub fn completed(&mut self) -> Option<FrameToken> {
        let slot = self
            .slots
            .iter_mut()
            .flatten()
            .find(|s| s.published && s.rendered && s.accepted && !s.reported)?;
        slot.reported = true;
        let token = slot.lease.token;
        self.reclaim();
        Some(token)
    }
    fn reclaim(&mut self) {
        for slot in &mut self.slots {
            if slot.is_some_and(|s| s.rendered && s.released && s.reported) {
                *slot = None;
            }
        }
    }
    pub fn invalidate(&mut self, epoch: u64) -> Result<(), Error> {
        if epoch <= self.epoch {
            return Err(Error::Invalid);
        }
        self.epoch = epoch;
        Ok(())
    }
}
