//! ABI 6 atomic, bounded scene publication. Legacy OGSC messages stay 4 KiB.
use crate::AppError;
pub const SEGMENT_CAPACITY: usize = 4;
pub const NODE_CAPACITY: usize = super::NODE_CAPACITY * SEGMENT_CAPACITY;
pub const BEGIN_BYTES: usize = 16;
/// Two low bits of a syscall tag carry the segment index, never a pointer.
pub const GENERATION_MAX: u64 = u64::MAX >> 2;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum PointerPhase {
    Down,
    Move,
    Up,
    Cancel,
}
/// Public input geometry only; ownership is supplied by the host.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PointerSample {
    pub node: u16,
    pub pointer: u8,
    pub phase: PointerPhase,
    pub x: i32,
    pub y: i32,
    pub timestamp: u64,
    pub viewport_revision: u32,
    pub scene_generation: u64,
}
impl PointerSample {
    pub fn validate(self) -> Result<(), AppError> {
        if self.node == 0
            || self.pointer != 0
            || self.viewport_revision == 0
            || self.scene_generation == 0
            || self.scene_generation > GENERATION_MAX
            || !(-65535..=65535).contains(&self.x)
            || !(-65535..=65535).contains(&self.y)
        {
            return Err(AppError::Invalid);
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Begin {
    pub generation: u64,
    pub segments: u8,
}
/// Exact geometric coalescing shared by UI and service mailboxes. Retaining
/// both endpoints preserves every excursion; turns/reversals are never merged.
pub fn coalesces_move(previous: [i32; 2], prior: PointerSample, next: PointerSample) -> bool {
    if prior.phase != PointerPhase::Move
        || next.phase != PointerPhase::Move
        || prior.validate().is_err()
        || next.validate().is_err()
        || previous.iter().any(|v| !(-65535..=65535).contains(v))
        || prior.timestamp > next.timestamp
        || prior.node != next.node
        || prior.pointer != next.pointer
        || prior.scene_generation != next.scene_generation
        || prior.viewport_revision != next.viewport_revision
    {
        return false;
    }
    let (a, b, c) = (previous, [prior.x, prior.y], [next.x, next.y]);
    let (abx, aby, acx, acy) = (
        i64::from(b[0]) - i64::from(a[0]),
        i64::from(b[1]) - i64::from(a[1]),
        i64::from(c[0]) - i64::from(a[0]),
        i64::from(c[1]) - i64::from(a[1]),
    );
    abx * acy == aby * acx
        && (a[0].min(c[0])..=a[0].max(c[0])).contains(&b[0])
        && (a[1].min(c[1])..=a[1].max(c[1])).contains(&b[1])
}
impl Begin {
    pub fn for_nodes(generation: u64, nodes: usize) -> Result<Self, AppError> {
        if nodes > NODE_CAPACITY {
            return Err(AppError::Capacity);
        }
        let value = Self {
            generation,
            segments: nodes.max(1).div_ceil(super::NODE_CAPACITY) as u8,
        };
        value.validate()?;
        Ok(value)
    }
    pub fn validate(self) -> Result<(), AppError> {
        if self.generation == 0
            || self.generation > GENERATION_MAX
            || !(1..=SEGMENT_CAPACITY as u8).contains(&self.segments)
        {
            return Err(AppError::Invalid);
        }
        Ok(())
    }
    pub fn encode(self, out: &mut [u8]) -> Result<usize, AppError> {
        self.validate()?;
        let out = out.get_mut(..BEGIN_BYTES).ok_or(AppError::Capacity)?;
        out[..8].copy_from_slice(&[b'O', b'G', b'S', b'B', 1, self.segments, 0, 0]);
        out[8..16].copy_from_slice(&self.generation.to_le_bytes());
        Ok(BEGIN_BYTES)
    }
    pub fn decode(input: &[u8]) -> Result<Self, AppError> {
        if input.len() != BEGIN_BYTES || input[..5] != *b"OGSB\x01" || input[6..8] != [0, 0] {
            return Err(AppError::Invalid);
        }
        let value = Self {
            generation: u64::from_le_bytes(input[8..16].try_into().map_err(|_| AppError::Invalid)?),
            segments: input[5],
        };
        value.validate()?;
        Ok(value)
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Segment {
    pub generation: u64,
    pub index: u8,
}
impl Segment {
    pub fn tag(self) -> Result<u64, AppError> {
        Begin {
            generation: self.generation,
            segments: 1,
        }
        .validate()?;
        if usize::from(self.index) >= SEGMENT_CAPACITY {
            return Err(AppError::Invalid);
        }
        Ok((self.generation << 2) | u64::from(self.index))
    }
    pub fn from_tag(tag: u64) -> Result<Self, AppError> {
        let value = Self {
            generation: tag >> 2,
            index: (tag & 3) as u8,
        };
        value.tag()?;
        Ok(value)
    }
}

#[cfg(feature = "metadata")]
mod retained {
    use super::*;
    use crate::{
        AppId,
        scene::{AppScene, Node, NodeKind},
    };
    use alloc::boxed::Box;
    use alloc::sync::Arc;
    /// Supplied only by the supervisor, never decoded from application bytes.
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct Owner {
        pub application: AppId,
        pub instance: u64,
        pub epoch: u64,
    }
    struct Chunk(AppScene);
    impl Drop for Chunk {
        fn drop(&mut self) {
            self.0.clear();
        }
    }
    /// Validated chunks in painter order. Allocation happens at admission only.
    pub struct SceneSet {
        chunks: [Option<Box<Chunk>>; SEGMENT_CAPACITY],
        count: u8,
        generation: u64,
    }
    impl SceneSet {
        pub fn generation(&self) -> u64 {
            self.generation
        }
        pub fn first(&self) -> &AppScene {
            &self.chunks[0]
                .as_ref()
                .expect("committed scene has a first chunk")
                .0
        }
        pub fn chunks(
            &self,
        ) -> impl DoubleEndedIterator<Item = &AppScene> + ExactSizeIterator + Clone {
            self.chunks[..usize::from(self.count)]
                .iter()
                .map(|c| &c.as_ref().expect("committed chunks are contiguous").0)
        }
        pub fn nodes(&self) -> impl DoubleEndedIterator<Item = &Node> + Clone {
            self.chunks().flat_map(|s| s.nodes.iter().flatten())
        }
        pub fn animations(&self) -> impl Iterator<Item = &crate::vector::Animation> + Clone {
            self.chunks().flat_map(|s| s.animations.iter().flatten())
        }
        pub fn retained_bytes(&self) -> usize {
            core::mem::size_of::<Self>()
                + self.chunks.iter().flatten().count() * core::mem::size_of::<Chunk>()
        }
        /// Trusted interpreters use this same validation, not a second scene path.
        pub fn from_segments(
            generation: u64,
            segments: impl IntoIterator<Item = AppScene>,
        ) -> Result<Self, AppError> {
            let mut chunks: [Option<Box<Chunk>>; SEGMENT_CAPACITY] = core::array::from_fn(|_| None);
            let mut count = 0;
            for scene in segments {
                let chunk = Chunk(scene);
                if count == SEGMENT_CAPACITY {
                    return Err(AppError::Capacity);
                }
                chunk.0.validate()?;
                chunks[count] = Some(Box::new(chunk));
                count += 1;
            }
            let value = Self {
                chunks,
                count: count as u8,
                generation,
            };
            value.validate()?;
            Ok(value)
        }
        pub fn validate(&self) -> Result<(), AppError> {
            Begin {
                generation: self.generation,
                segments: self.count,
            }
            .validate()?;
            let first = self.first();
            let mut ids = [0u16; NODE_CAPACITY];
            let (mut count, mut animations, mut vectors) = (0, 0, 0);
            let (mut x, mut y, mut row) = (0u32, 0u32, 0u32);
            for (index, scene) in self.chunks().enumerate() {
                scene.validate()?;
                if !same_header(first, scene)
                    || (index + 1 < usize::from(self.count)
                        && scene.nodes.iter().flatten().count() != super::super::NODE_CAPACITY)
                {
                    return Err(AppError::Invalid);
                }
                if usize::from(self.count) > 1 && scene.nodes[0].is_none() {
                    return Err(AppError::Invalid);
                }
                animations += scene.animations.iter().flatten().count();
                if animations > crate::vector::ANIMATION_CAPACITY {
                    return Err(AppError::Capacity);
                }
                for node in scene.nodes.iter().flatten() {
                    if ids[..count].contains(&node.id) {
                        return Err(AppError::Invalid);
                    }
                    ids[count] = node.id;
                    count += 1;
                    if node.kind == NodeKind::Vector {
                        vectors += 1;
                        if vectors > gen_vector::atlas::INSTANCES {
                            return Err(AppError::Capacity);
                        }
                        let (w, h) = (u32::from(node.width), u32::from(node.height));
                        if x + w > 256 {
                            x = 0;
                            y += row;
                            row = 0;
                        }
                        if y + h > 128 {
                            return Err(AppError::Capacity);
                        }
                        x += w;
                        row = row.max(h);
                    }
                }
            }
            Ok(())
        }
    }
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum Difference {
        Identical,
        Content { nodes: u128 },
        Structure,
    }
    impl SceneSet {
        pub fn difference(&self, old: &Self) -> Difference {
            if self.count != old.count {
                return Difference::Structure;
            }
            let mut changed = 0u128;
            for (index, (next, previous)) in self.chunks().zip(old.chunks()).enumerate() {
                match next.difference(previous) {
                    super::super::SceneDiff::Identical => {}
                    super::super::SceneDiff::Content { nodes } => {
                        changed |= u128::from(nodes) << (index * super::super::NODE_CAPACITY)
                    }
                    super::super::SceneDiff::Structure => return Difference::Structure,
                }
            }
            if changed == 0 {
                Difference::Identical
            } else {
                Difference::Content { nodes: changed }
            }
        }
    }
    fn same_header(a: &AppScene, b: &AppScene) -> bool {
        a.viewport == b.viewport
            && a.scroll == b.scroll
            && a.navigation == b.navigation
            && a.chrome == b.chrome
            && a.title == b.title
    }
    /// Three retained publications for a supervised interpreter. Prepared once
    /// at admission, then reused only after every reader released its Arc.
    pub struct ScenePool {
        slots: [Arc<SceneSet>; Self::CAPACITY],
    }
    impl ScenePool {
        pub const CAPACITY: usize = 3;
        pub fn new() -> Result<Self, AppError> {
            Ok(Self {
                slots: core::array::from_fn(|_| {
                    Arc::new(SceneSet {
                        chunks: core::array::from_fn(|_| {
                            Some(Box::new(Chunk(AppScene::default())))
                        }),
                        count: 0,
                        generation: 0,
                    })
                }),
            })
        }
        pub fn retained_bytes(&self) -> usize {
            core::mem::size_of::<Self>()
                + self
                    .slots
                    .iter()
                    .map(|s| s.retained_bytes() + 2 * core::mem::size_of::<usize>())
                    .sum::<usize>()
        }
        pub fn publish(
            &mut self,
            begin: Begin,
            mut compose: impl FnMut(u8, &mut AppScene) -> Result<(), AppError>,
        ) -> Result<Arc<SceneSet>, AppError> {
            begin.validate()?;
            let slot = self
                .slots
                .iter_mut()
                .find(|s| Arc::strong_count(s) == 1 && Arc::weak_count(s) == 0)
                .ok_or(AppError::Busy)?;
            let set = Arc::get_mut(slot).ok_or(AppError::Busy)?;
            Self::erase(set);
            let result = (|| {
                for index in 0..begin.segments {
                    compose(
                        index,
                        &mut set.chunks[usize::from(index)]
                            .as_mut()
                            .ok_or(AppError::Invalid)?
                            .0,
                    )?;
                }
                set.count = begin.segments;
                set.generation = begin.generation;
                set.validate()
            })();
            if let Err(error) = result {
                Self::erase(set);
                return Err(error);
            }
            Ok(Arc::clone(slot))
        }
        /// Requires all projections to have been retired first. No published
        /// frame can ever be mutated in place, including during revocation.
        pub fn clear(&mut self) -> Result<(), AppError> {
            if self
                .slots
                .iter()
                .any(|s| Arc::strong_count(s) != 1 || Arc::weak_count(s) != 0)
            {
                return Err(AppError::Busy);
            }
            for slot in &mut self.slots {
                Self::erase(Arc::get_mut(slot).ok_or(AppError::Busy)?);
            }
            Ok(())
        }
        fn erase(set: &mut SceneSet) {
            for chunk in set.chunks.iter_mut().flatten() {
                chunk.0.clear();
            }
            set.count = 0;
            set.generation = 0;
        }
    }
    /// One invocation owns four prepared chunks. Construct outside the SVC;
    /// begin/segment/commit/abort do not allocate, perform I/O or expose staging.
    pub struct Assembler {
        owner: Owner,
        slots: [Option<Box<Chunk>>; SEGMENT_CAPACITY],
        begin: Option<Begin>,
        received: u8,
        watermark: u64,
        committed: bool,
    }
    impl Assembler {
        pub fn active(&self) -> bool {
            self.begin.is_some() || self.committed
        }
        pub fn new(owner: Owner) -> Self {
            Self {
                owner,
                slots: core::array::from_fn(|_| Some(Box::new(Chunk(AppScene::default())))),
                begin: None,
                received: 0,
                watermark: 0,
                committed: false,
            }
        }
        fn admits(&self, owner: Owner) -> Result<(), AppError> {
            if self.owner != owner {
                Err(AppError::StaleInstance)
            } else {
                Ok(())
            }
        }
        pub fn begin(&mut self, owner: Owner, value: Begin) -> Result<(), AppError> {
            self.admits(owner)?;
            value.validate()?;
            if self.committed {
                return Err(AppError::Busy);
            }
            if value.generation <= self.watermark {
                return Err(AppError::StaleInstance);
            }
            self.erase();
            self.watermark = value.generation;
            self.begin = Some(value);
            Ok(())
        }
        pub fn segment(
            &mut self,
            owner: Owner,
            tag: Segment,
            mut scene: AppScene,
        ) -> Result<(), AppError> {
            let result = self
                .admits(owner)
                .and_then(|_| self.accepts_segment(tag, &scene));
            if let Err(error) = result {
                scene.clear();
                return Err(error);
            }
            let chunk = self.slots[usize::from(tag.index)]
                .as_mut()
                .ok_or(AppError::Busy)?;
            chunk.0.clear();
            chunk.0 = scene;
            self.received |= 1 << tag.index;
            Ok(())
        }
        fn accepts_segment(&self, tag: Segment, scene: &AppScene) -> Result<(), AppError> {
            tag.tag()?;
            let begin = self.begin.ok_or(AppError::Invalid)?;
            if tag.generation != begin.generation {
                return Err(AppError::StaleInstance);
            }
            if tag.index >= begin.segments || self.received & (1 << tag.index) != 0 {
                return Err(AppError::Invalid);
            }
            scene.validate()?;
            for (index, slot) in self
                .slots
                .iter()
                .enumerate()
                .filter(|(i, _)| self.received & (1 << i) != 0)
            {
                let _ = index;
                let previous = &slot.as_ref().ok_or(AppError::Invalid)?.0;
                if !same_header(previous, scene)
                    || scene
                        .nodes
                        .iter()
                        .flatten()
                        .any(|n| previous.nodes.iter().flatten().any(|p| p.id == n.id))
                {
                    return Err(AppError::Invalid);
                }
            }
            Ok(())
        }
        pub fn commit(&mut self, owner: Owner, generation: u64) -> Result<SceneSet, AppError> {
            self.admits(owner)?;
            let begin = self.begin.ok_or(AppError::Invalid)?;
            if generation != begin.generation {
                return Err(AppError::StaleInstance);
            }
            if self.received != (1 << begin.segments) - 1 {
                return Err(AppError::Busy);
            }
            let mut set = SceneSet {
                chunks: core::array::from_fn(|_| None),
                count: begin.segments,
                generation,
            };
            // Move only after every segment arrived; failed global validation
            // retires the entire candidate, never any previously published set.
            for index in 0..usize::from(begin.segments) {
                set.chunks[index] = self.slots[index].take();
            }
            self.begin = None;
            self.received = 0;
            self.committed = true;
            set.validate()?;
            Ok(set)
        }
        pub fn abort(&mut self, owner: Owner, generation: u64) -> Result<(), AppError> {
            self.admits(owner)?;
            if self.begin.is_none_or(|b| b.generation != generation) {
                return Err(AppError::StaleInstance);
            }
            self.erase();
            Ok(())
        }
        fn erase(&mut self) {
            for slot in self.slots.iter_mut().flatten() {
                slot.0.clear();
            }
            self.begin = None;
            self.received = 0;
        }
    }
}
#[cfg(feature = "metadata")]
pub use retained::{Assembler, Difference, Owner, ScenePool, SceneSet};
