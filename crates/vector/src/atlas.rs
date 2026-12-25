//! Bounded incremental raster jobs. Publication includes pixels AND placement.
//! The consumer uploads staging only after all previous GPU readers retire, then
//! calls `publish`; a failed/busy upload keeps the previous complete image.
use crate::{
    Error,
    animation::{Clock, Control},
    raster::{self, Options, Scratch},
    resource::Resource,
};
use alloc::{sync::Arc, vec, vec::Vec};
use zeroize::Zeroize;
pub const WIDTH: usize = 256;
pub const HEIGHT: usize = 128;
pub const PIXELS: usize = WIDTH * HEIGHT;
pub const INSTANCES: usize = 32;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rect {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
}
#[derive(Clone)]
pub struct Instance {
    pub node: u16,
    pub resource: Arc<Resource>,
    pub rect: Rect,
    pub clock: Clock,
    pub generation: u16,
}
pub struct Atlas {
    instances: Vec<Instance>,
    published: Vec<Instance>,
    front: Vec<u8>,
    back: Vec<u8>,
    tile: Vec<u32>,
    scratch: Scratch,
    job: Option<Job>,
    ready: bool,
    revision: u64,
    visible: bool,
    reduced: bool,
    color: u32,
    next: Option<u64>,
    sampled: u64,
}
struct Job {
    index: usize,
    row: usize,
    time: u64,
    options: Options,
}
impl Default for Atlas {
    fn default() -> Self {
        Self::new()
    }
}
impl Atlas {
    /// Conservative owned allocation accounting; immutable resources are
    /// charged separately once by Resource, including shared snapshots.
    pub fn retained_bytes(&self) -> usize {
        core::mem::size_of::<Self>()
            + self.front.capacity()
            + self.back.capacity()
            + self.tile.capacity() * 4
            + (self.instances.capacity() + self.published.capacity())
                * core::mem::size_of::<Instance>()
            + crate::raster::SCRATCH_BYTES
    }
    pub fn new() -> Self {
        Self {
            instances: Vec::with_capacity(INSTANCES),
            published: Vec::with_capacity(INSTANCES),
            front: vec![0; PIXELS * 4],
            back: vec![0; PIXELS * 4],
            tile: vec![0; PIXELS],
            scratch: Scratch::default(),
            job: None,
            ready: false,
            revision: 0,
            visible: false,
            reduced: false,
            color: 0xffffffff,
            next: None,
            sampled: 0,
        }
    }
    pub fn configure(
        &mut self,
        mut entries: Vec<Instance>,
        now: u64,
        color: u32,
        reduced: bool,
    ) -> Result<(), Error> {
        if entries.len() > INSTANCES
            || entries
                .iter()
                .filter(|e| e.resource.document().animated())
                .count()
                > crate::animation::INSTANCE_LIMIT
        {
            return Err(Error::Capacity);
        }
        for (i, e) in entries.iter().enumerate() {
            let r = e.rect;
            if r.width == 0
                || r.height == 0
                || usize::from(r.x) + usize::from(r.width) > WIDTH
                || usize::from(r.y) + usize::from(r.height) > HEIGHT
                || entries[..i]
                    .iter()
                    .any(|p| p.node == e.node || overlap(r, p.rect))
            {
                return Err(Error::Capacity);
            }
        }
        for e in &mut entries {
            e.clock.set_visible(self.visible, now);
        }
        // Applications may publish unrelated text/actions while a raster job
        // is in flight. Preserve its progress and sampled time unless a vector
        // input actually changed. Identity pins immutable signed geometry.
        if self.color == color
            && self.reduced == reduced
            && self.instances.len() == entries.len()
            && self.instances.iter().zip(&entries).all(|(a, b)| {
                a.node == b.node
                    && Arc::ptr_eq(&a.resource, &b.resource)
                    && a.rect == b.rect
                    && a.clock == b.clock
                    && a.generation == b.generation
            })
        {
            return Ok(());
        }
        self.instances = entries;
        self.color = color;
        self.reduced = reduced;
        self.start(now);
        Ok(())
    }
    pub fn instances(&self) -> &[Instance] {
        &self.instances
    }
    pub fn published(&self) -> &[Instance] {
        &self.published
    }
    pub fn control(
        &mut self,
        node: u16,
        generation: u16,
        control: Control,
        now: u64,
    ) -> Result<(), Error> {
        let e = self
            .instances
            .iter_mut()
            .find(|e| e.node == node)
            .ok_or(Error::Reference)?;
        if e.generation != generation {
            e.generation = generation;
            e.clock.control(control, now);
            self.start(now);
        }
        Ok(())
    }
    pub fn set_visible(&mut self, visible: bool, now: u64) {
        if self.visible != visible {
            for e in &mut self.instances {
                e.clock.set_visible(visible, now);
            }
            self.visible = visible;
            if visible {
                self.start(now);
            } else {
                self.job = None;
                self.ready = false;
                self.next = None;
                self.back.as_mut_slice().zeroize();
            }
        }
    }
    pub fn appearance(&mut self, color: u32, reduced: bool, now: u64) {
        if self.color != color || self.reduced != reduced {
            self.color = color;
            self.reduced = reduced;
            self.start(now);
        }
    }
    fn start(&mut self, now: u64) {
        self.sampled = now;
        self.back.as_mut_slice().zeroize();
        self.ready = false;
        self.job = Some(Job {
            index: 0,
            row: 0,
            time: now,
            options: Options {
                current_color: self.color,
                time_ms: 0,
                reduced_motion: self.reduced,
            },
        });
        self.next = Some(now);
    }
    pub fn pixels(&self) -> &[u8] {
        &self.front
    }
    pub fn staging(&self) -> Option<&[u8]> {
        self.ready.then_some(&self.back)
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn next_deadline(&self) -> Option<u64> {
        if self.visible { self.next } else { None }
    }
    /// At most four scanlines per scheduling step. No partial surface is visible.
    pub fn step(&mut self, now: u64) -> Result<(), Error> {
        if !self.visible || self.ready || self.next.is_none_or(|t| now < t) {
            return Ok(());
        }
        if self.job.is_none() {
            self.start(now);
        }
        let result = self.rows();
        if result.is_err() {
            self.back.as_mut_slice().zeroize();
            self.job = None;
            self.ready = false;
            self.next = None;
            return result;
        }
        if self
            .job
            .as_ref()
            .is_some_and(|j| j.index == self.instances.len())
        {
            self.job = None;
            self.ready = true;
        } else {
            self.next = Some(now.saturating_add(1));
        }
        Ok(())
    }
    fn rows(&mut self) -> Result<(), Error> {
        let job = self.job.as_mut().ok_or(Error::Invalid)?;
        if let Some(e) = self.instances.get(job.index) {
            let w = usize::from(e.rect.width);
            let h = usize::from(e.rect.height);
            let end = (job.row + 4).min(h);
            let options = Options {
                time_ms: e.clock.time(job.time),
                ..job.options
            };
            raster::render_resource_rows(
                &e.resource,
                w,
                h,
                &mut self.tile[..w * h],
                &mut self.scratch,
                options,
                job.row..end,
            )?;
            for y in job.row..end {
                let at = ((usize::from(e.rect.y) + y) * WIDTH + usize::from(e.rect.x)) * 4;
                for (x, p) in self.tile[y * w..(y + 1) * w].iter().enumerate() {
                    self.back[at + x * 4..at + x * 4 + 4].copy_from_slice(&p.to_be_bytes());
                }
            }
            job.row = end;
            if end == h {
                job.index += 1;
                job.row = 0;
            }
        }
        Ok(())
    }
    pub fn publish(&mut self, now: u64) -> bool {
        if !self.ready {
            return false;
        }
        core::mem::swap(&mut self.front, &mut self.back);
        self.published.clear();
        self.published.extend(self.instances.iter().cloned());
        self.ready = false;
        self.revision = self.revision.saturating_add(1);
        self.next = self
            .instances
            .iter()
            .filter_map(|e| {
                e.clock
                    .next_deadline(e.resource.document(), self.sampled, self.reduced, 16)
                    .map(|t| t.max(now))
            })
            .min();
        true
    }
    pub fn clear(&mut self) {
        self.invalidate_pixels(0);
        self.instances.clear();
        self.job = None;
        self.visible = false;
        self.next = None;
    }
    /// A new GPU epoch retires all sampled pixels. Immutable signed geometry
    /// and the current clocks may survive; actual UI revocation calls `clear`.
    pub fn invalidate_pixels(&mut self, now: u64) {
        self.front.as_mut_slice().zeroize();
        self.back.as_mut_slice().zeroize();
        self.tile.as_mut_slice().zeroize();
        self.scratch.clear_pixels();
        self.published.clear();
        self.revision = self.revision.saturating_add(1);
        self.start(now);
    }
}
impl Drop for Atlas {
    fn drop(&mut self) {
        self.clear();
    }
}
fn overlap(a: Rect, b: Rect) -> bool {
    u32::from(a.x) < u32::from(b.x) + u32::from(b.width)
        && u32::from(b.x) < u32::from(a.x) + u32::from(a.width)
        && u32::from(a.y) < u32::from(b.y) + u32::from(b.height)
        && u32::from(b.y) < u32::from(a.y) + u32::from(a.height)
}
