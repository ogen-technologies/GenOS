//! Bounded handoff from an input producer to presentation. Synchronisation is
//! the driver's responsibility; this queue has no hardware or UI dependency.
use crate::{InputEvent, InputSample, TouchPhase};

pub struct EventQueue<const N: usize> {
    events: [Option<InputSample>; N],
    head: usize,
    len: usize,
    cancel: bool,
    cancel_at: Option<u64>,
    resync: bool,
    power: Option<InputSample>,
}
impl<const N: usize> Default for EventQueue<N> {
    fn default() -> Self {
        Self::new()
    }
}
impl<const N: usize> EventQueue<N> {
    pub const fn new() -> Self {
        assert!(N >= 2 && N <= 1024);
        Self {
            events: [None; N],
            head: 0,
            len: 0,
            cancel: false,
            cancel_at: None,
            resync: false,
            power: None,
        }
    }
    /// Never silently discard movement: an omitted excursion could turn a
    /// swipe into a click. Exhaustion cancels capture and requires a fresh down.
    pub fn push(&mut self, event: InputEvent) {
        self.push_sample(InputSample::unstamped(event));
    }
    pub fn push_at(&mut self, event: InputEvent, at_us: u64) {
        self.push_sample(InputSample::observed(event, at_us));
    }
    pub fn push_sample(&mut self, sample: InputSample) {
        let event = sample.event;
        if let InputEvent::SystemButton(_) = event {
            // A screen boundary discards queued typing/touches. Keep a reserved
            // edge even under overload; repeated unconsumed edges coalesce.
            self.events.fill(None);
            self.head = 0;
            self.len = 0;
            self.cancel = true;
            self.cancel_at = sample.observed_at_us;
            self.resync = true;
            self.power = Some(sample);
            return;
        }
        if self.power.is_some() {
            return;
        }
        if self.resync
            && let InputEvent::Touch { phase, .. } = event
        {
            if phase != TouchPhase::Down {
                return;
            }
            self.resync = false;
        }
        if self.len == N {
            self.events.fill(None);
            self.head = 0;
            self.len = 0;
            self.cancel = true;
            self.cancel_at = sample.observed_at_us;
            self.resync = true;
            return;
        }
        self.events[(self.head + self.len) % N] = Some(sample);
        self.len += 1;
    }
    pub fn pop(&mut self) -> Option<InputEvent> {
        self.pop_sample().map(|sample| sample.event)
    }
    pub fn pop_sample(&mut self) -> Option<InputSample> {
        if let Some(button) = self.power.take() {
            return Some(button);
        }
        if core::mem::take(&mut self.cancel) {
            return Some(InputSample {
                event: InputEvent::Touch {
                    x: 0,
                    y: 0,
                    phase: TouchPhase::Cancel,
                },
                observed_at_us: self.cancel_at.take(),
            });
        }
        if self.len == 0 {
            return None;
        }
        let event = self.events[self.head].take();
        self.head = (self.head + 1) % N;
        self.len -= 1;
        event
    }
}
