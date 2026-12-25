//! Public input metadata only. The actor provides synchronization and global
//! order tickets shared with its ordinary jobs. No allocation, I/O or authority.
use super::Queue;
use gen_app_contract::{
    AppId, AppInstanceId,
    scene::{
        ViewportMetrics,
        segmented::{PointerPhase, PointerSample},
    },
};
pub const CAPACITY: usize = 16;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Scope {
    pub epoch: u64,
    pub app: AppId,
    pub instance: AppInstanceId,
    pub request: u64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Viewport {
    pub window_generation: u64,
    pub metrics: ViewportMetrics,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event {
    Pointer(PointerSample),
    Viewport(Viewport),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Input {
    pub order: u64,
    pub scope: Scope,
    pub event: Event,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Admission {
    Queued,
    Coalesced,
    Cancelled,
    Rejected,
}
#[derive(Clone, Copy)]
struct Entry {
    input: Input,
    previous: Option<[i32; 2]>,
}
#[derive(Clone, Copy)]
struct Active {
    scope: Scope,
    last: PointerSample,
}
pub struct Inputs {
    queue: Queue<Entry, CAPACITY>,
    active: Option<Active>,
    watermark: u64,
}
impl Default for Inputs {
    fn default() -> Self {
        Self::new()
    }
}
impl Inputs {
    pub const fn new() -> Self {
        Self {
            queue: Queue::new(),
            active: None,
            watermark: 0,
        }
    }
    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }
    pub fn front_order(&self) -> Option<u64> {
        self.queue.front().map(|e| e.input.order)
    }
    pub fn clear(&mut self) {
        while self.queue.pop().is_some() {}
        self.active = None;
    }
    pub fn retire_epoch(&mut self, epoch: u64) {
        let len = self.queue.len();
        for _ in 0..len {
            let entry = self.queue.pop().expect("bounded queue length");
            if entry.input.scope.epoch == epoch {
                let _ = self.queue.push(entry);
            }
        }
        if self.active.is_some_and(|a| a.scope.epoch != epoch) {
            self.active = None;
        }
    }
    pub fn retire_app(&mut self, app: AppId) {
        let len = self.queue.len();
        for _ in 0..len {
            let entry = self.queue.pop().expect("bounded queue length");
            if entry.input.scope.app != app {
                let _ = self.queue.push(entry);
            }
        }
        if self.active.is_some_and(|a| a.scope.app == app) {
            self.active = None;
        }
    }
    /// Coalescing is allowed only without another actor job between samples.
    /// The removed point must lie on the segment between its retained predecessor
    /// and the new point: turns, reversals and every maximum excursion survive.
    pub fn push(&mut self, input: Input, previous_order: u64) -> Admission {
        if input.order <= self.watermark {
            return Admission::Rejected;
        }
        self.watermark = input.order;
        if input.order == 0
            || input.scope.epoch == 0
            || input.scope.request == 0
            || input.scope.instance.generation == 0
        {
            return Admission::Rejected;
        }
        let Event::Pointer(sample) = input.event else {
            let Event::Viewport(v) = input.event else {
                unreachable!()
            };
            if v.window_generation == 0 || v.metrics.validate().is_err() {
                return Admission::Rejected;
            }
            let limit = CAPACITY - usize::from(self.active.is_some());
            if self.queue.len() >= limit {
                return Admission::Rejected;
            }
            return self.append(input, None);
        };
        if sample.validate().is_err() {
            return Admission::Rejected;
        }
        if sample.phase == PointerPhase::Down {
            if let Some(active) = self.active {
                return self.cancel(active, input.order, sample.timestamp);
            }
            // Keep room for at least one Move AND a terminal sample.
            if self.queue.len() >= CAPACITY - 2 {
                return Admission::Rejected;
            }
            self.active = Some(Active {
                scope: input.scope,
                last: sample,
            });
            return self.append(input, None);
        }
        let Some(active) = self.active else {
            return Admission::Rejected;
        };
        if active.scope != input.scope || !same_stream(active.last, sample) {
            return Admission::Rejected;
        }
        if sample.timestamp < active.last.timestamp {
            return self.cancel(active, input.order, active.last.timestamp);
        }
        if sample.phase != PointerPhase::Move {
            // The reserved slot means Up/Cancel is never silently lost.
            let result = self.append(input, None);
            self.active = None;
            return result;
        }
        if let Some(last) = self.queue.back_mut()
            && last.input.order == previous_order
            && last.input.scope == input.scope
            && let Event::Pointer(prior) = last.input.event
            && prior.phase == PointerPhase::Move
            && same_stream(prior, sample)
            && let Some(pivot) = last.previous
            && gen_app_contract::scene::segmented::coalesces_move(pivot, prior, sample)
        {
            last.input = input;
            self.active = Some(Active {
                scope: input.scope,
                last: sample,
            });
            return Admission::Coalesced;
        }
        if self.queue.len() >= CAPACITY - 1 {
            return self.cancel(active, input.order, sample.timestamp);
        }
        let result = self.append(input, Some([active.last.x, active.last.y]));
        self.active = Some(Active {
            scope: input.scope,
            last: sample,
        });
        result
    }
    fn append(&mut self, input: Input, previous: Option<[i32; 2]>) -> Admission {
        if self.queue.push(Entry { input, previous }).is_ok() {
            Admission::Queued
        } else {
            Admission::Rejected
        }
    }
    fn cancel(&mut self, active: Active, order: u64, now: u64) -> Admission {
        let sample = PointerSample {
            phase: PointerPhase::Cancel,
            timestamp: now.max(active.last.timestamp),
            ..active.last
        };
        let result = self.append(
            Input {
                order,
                scope: active.scope,
                event: Event::Pointer(sample),
            },
            None,
        );
        self.active = None;
        if result == Admission::Queued {
            Admission::Cancelled
        } else {
            result
        }
    }
    pub fn pop(&mut self) -> Option<Input> {
        self.queue.pop().map(|e| e.input)
    }
}
pub fn metadata_first(metadata: Option<u64>, ordinary: Option<u64>) -> bool {
    metadata.is_some_and(|m| ordinary.is_none_or(|b| m < b))
}
fn same_stream(a: PointerSample, b: PointerSample) -> bool {
    a.node == b.node
        && a.pointer == b.pointer
        && a.viewport_revision == b.viewport_revision
        && a.scene_generation == b.scene_generation
}
/// A full Shell projection is still required for every other job. These stamps
/// only elide it after an admitted supervised memory-input dispatch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProjectionStamp {
    pub registry: u64,
    pub privacy: u64,
    pub epoch: u64,
    pub display: u64,
    pub unlocked: bool,
    pub changed: bool,
}
impl ProjectionStamp {
    pub fn can_reuse(self, next: Self) -> bool {
        !self.changed && !next.changed && self == next
    }
}
const _: () = assert!(core::mem::size_of::<Inputs>() <= 4096);
