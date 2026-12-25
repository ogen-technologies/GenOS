//! Cooperative two-bank collection. All buffers and tree frames are reserved
//! before the first write. Each step copies bounded sectors and keeps old roots
//! readable until the final durability barrier publishes the whole new bank.
use super::*;
use crate::collection::{FANOUT, Link, MAX_DEPTH, NODE_BYTES, Node, RecordKey};
use gen_crypto::DigestState;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReclaimProgress {
    Pending,
    Complete,
}
enum Phase {
    Entry,
    Payload,
    NodeRead,
    NodeVisit,
    NodeWrite,
    DataBarrier,
    Directory,
    RootBarrier,
}
struct Frame {
    source: Link,
    node: Node,
    bytes: Vec<u8>,
    item: usize,
    offset: u64,
    target: u64,
    lower: Option<RecordKey>,
}

impl Frame {
    fn new() -> Result<Self, StoreError> {
        let mut node = Node::empty(0, 0);
        node.items
            .try_reserve_exact(FANOUT)
            .map_err(|_| StoreError::Capacity)?;
        Ok(Self {
            source: Link {
                key: RecordKey([0; 16]),
                sector: 0,
                length: 0,
                revision: 0,
                digest: [0; 32],
                live: 0,
                records: 0,
            },
            node,
            bytes: vec![0; NODE_BYTES],
            item: 0,
            offset: 0,
            target: 0,
            lower: None,
        })
    }
    fn reset(&mut self, source: Link, lower: Option<RecordKey>) {
        self.source = source;
        self.item = 0;
        self.offset = 0;
        self.lower = lower;
        self.node.items.clear();
    }
}
pub(super) struct Job {
    next: Directory,
    header: Vec<u8>,
    phase: Phase,
    entry: usize,
    offset: u64,
    frames: Vec<Frame>,
    depth: usize,
    payload: Option<Link>,
    target: u64,
    hash: DigestState,
}
impl<D: BlockDevice> ObjectStore<D> {
    pub fn reclaim_pending(&self) -> bool {
        self.reclaim.is_some()
    }
    pub fn start_reclaim(&mut self) -> Result<(), StoreError> {
        if self.poisoned {
            return Err(StoreError::Poisoned);
        }
        if self.reclaim.is_some() {
            return Err(StoreError::Busy);
        }
        if self
            .directory
            .live_sectors()?
            .checked_add(self.directory.reserved_sectors()?)
            .is_none_or(|n| n > self.bank_sectors)
        {
            return Err(StoreError::Capacity);
        }
        let mut next = self.directory.clone();
        next.generation = next.generation.checked_add(1).ok_or(StoreError::Capacity)?;
        next.bank ^= 1;
        next.tail = DATA_START + u64::from(next.bank) * self.bank_sectors;
        let mut frames = Vec::new();
        frames
            .try_reserve_exact(MAX_DEPTH)
            .map_err(|_| StoreError::Capacity)?;
        for _ in 0..MAX_DEPTH {
            frames.push(Frame::new()?)
        }
        self.reclaim = Some(Box::new(Job {
            next,
            header: vec![0; HEAD_BYTES],
            phase: Phase::Entry,
            entry: 0,
            offset: 0,
            frames,
            depth: 0,
            payload: None,
            target: 0,
            hash: DigestState::default(),
        }));
        Ok(())
    }
    /// At most `budget` (1..=128) I/O units. A unit reads/writes at most one
    /// sector each, or flushes. No allocation or whole-value copy occurs here.
    pub fn reclaim_step(&mut self, budget: u16) -> Result<ReclaimProgress, StoreError> {
        if self.poisoned {
            return Err(StoreError::Poisoned);
        }
        if budget == 0 || budget > 128 {
            return Err(StoreError::Capacity);
        }
        let Some(mut owned) = self.reclaim.take() else {
            return Ok(ReclaimProgress::Complete);
        };
        let job = owned.as_mut();
        let mut block = [0; SECTOR_SIZE];
        let bank_start = DATA_START + u64::from(self.directory.bank) * self.bank_sectors;
        let result = (|| {
            let mut left = budget;
            while left > 0 {
                match job.phase {
                    Phase::Entry => {
                        while job.entry < self.directory.entries.len()
                            && self.directory.entries[job.entry].is_none()
                        {
                            job.entry += 1;
                        }
                        if job.entry == self.directory.entries.len() {
                            encode_header_into(&job.next, &mut job.header);
                            job.phase = Phase::DataBarrier;
                            job.offset = 0;
                            continue;
                        }
                        let e = self.directory.entries[job.entry].ok_or(StoreError::Corrupt)?;
                        if e.kind == EntryKind::Object {
                            job.payload = Some(Link::from_entry(e));
                            job.target = job.next.tail;
                            job.offset = 0;
                            job.hash = DigestState::default();
                            job.phase = Phase::Payload;
                        } else {
                            job.depth = 0;
                            job.frames[0].reset(Link::from_entry(e), None);
                            job.phase = Phase::NodeRead;
                        }
                        continue;
                    }
                    Phase::Payload => {
                        let source = job.payload.ok_or(StoreError::Corrupt)?;
                        self.device
                            .read_sector(source.sector + job.offset, &mut block)
                            .map_err(|_| StoreError::Io)?;
                        let used = (source.length as u64)
                            .saturating_sub(job.offset * SECTOR_SIZE as u64)
                            .min(SECTOR_SIZE as u64) as usize;
                        job.hash.update(&block[..used]);
                        self.device
                            .write_sector(job.target + job.offset, &block)
                            .map_err(|_| StoreError::Io)?;
                        job.offset += 1;
                        if job.offset == sectors(source.length as usize) {
                            if core::mem::take(&mut job.hash).finish() != source.digest {
                                return Err(StoreError::Corrupt);
                            }
                            job.next.tail = job.target + job.offset;
                            job.offset = 0;
                            job.payload = None;
                            let current =
                                self.directory.entries[job.entry].ok_or(StoreError::Corrupt)?;
                            if current.kind == EntryKind::Object {
                                let e = job.next.entries[job.entry]
                                    .as_mut()
                                    .ok_or(StoreError::Corrupt)?;
                                e.sector = job.target;
                                job.entry += 1;
                                job.phase = Phase::Entry;
                            } else {
                                let frame = &mut job.frames[job.depth];
                                frame.node.items[frame.item].sector = job.target;
                                frame.item += 1;
                                job.phase = Phase::NodeVisit;
                            }
                        }
                    }
                    Phase::NodeRead => {
                        let f = &mut job.frames[job.depth];
                        if f.source.length as usize != NODE_BYTES
                            || f.source.sector < bank_start
                            || f.source
                                .sector
                                .checked_add((NODE_BYTES / SECTOR_SIZE) as u64)
                                .is_none_or(|n| n > self.directory.tail)
                        {
                            return Err(StoreError::Corrupt);
                        }
                        self.device
                            .read_sector(f.source.sector + f.offset, &mut block)
                            .map_err(|_| StoreError::Io)?;
                        let offset = f.offset as usize * SECTOR_SIZE;
                        f.bytes[offset..offset + SECTOR_SIZE].copy_from_slice(&block);
                        f.offset += 1;
                        if f.offset == (NODE_BYTES / SECTOR_SIZE) as u64 {
                            if job.depth == 0 {
                                let count = u16::from_le_bytes(f.bytes[18..20].try_into().unwrap())
                                    as usize;
                                if count > FANOUT {
                                    return Err(StoreError::Corrupt);
                                }
                                if count > 0 {
                                    let p = 64 + (count - 1) * 84;
                                    f.source.key =
                                        RecordKey(f.bytes[p..p + 16].try_into().unwrap());
                                }
                            }
                            f.node.decode_into(&f.bytes, f.source, bank_start)?;
                            if f.lower
                                .is_some_and(|k| f.node.items.first().is_some_and(|e| e.key <= k))
                            {
                                return Err(StoreError::Corrupt);
                            }
                            if job.depth > 0
                                && job.frames[job.depth - 1].node.height
                                    != job.frames[job.depth].node.height + 1
                            {
                                return Err(StoreError::Corrupt);
                            }
                            job.phase = Phase::NodeVisit;
                        }
                    }
                    Phase::NodeVisit => {
                        let f = &mut job.frames[job.depth];
                        if f.item == f.node.items.len() {
                            f.node.encode_into(&mut f.bytes)?;
                            f.offset = 0;
                            f.target = job.next.tail;
                            job.phase = Phase::NodeWrite;
                            continue;
                        }
                        let child = f.node.items[f.item];
                        if f.node.height == 0 {
                            job.payload = Some(child);
                            job.target = job.next.tail;
                            job.offset = 0;
                            job.hash = DigestState::default();
                            job.phase = Phase::Payload;
                        } else {
                            let lower = if f.item > 0 {
                                Some(f.node.items[f.item - 1].key)
                            } else {
                                f.lower
                            };
                            job.depth += 1;
                            if job.depth >= MAX_DEPTH {
                                return Err(StoreError::Corrupt);
                            }
                            job.frames[job.depth].reset(child, lower);
                            job.phase = Phase::NodeRead;
                        }
                        continue;
                    }
                    Phase::NodeWrite => {
                        let f = &mut job.frames[job.depth];
                        let offset = f.offset as usize * SECTOR_SIZE;
                        block.copy_from_slice(&f.bytes[offset..offset + SECTOR_SIZE]);
                        self.device
                            .write_sector(f.target + f.offset, &block)
                            .map_err(|_| StoreError::Io)?;
                        f.offset += 1;
                        if f.offset == (NODE_BYTES / SECTOR_SIZE) as u64 {
                            job.next.tail = f.target + f.offset;
                            let (live, records) = f.node.totals()?;
                            let link = Link {
                                key: f.node.items.last().map_or(RecordKey([0; 16]), |e| e.key),
                                sector: f.target,
                                length: NODE_BYTES as u32,
                                revision: f.node.revision,
                                digest: digest(&f.bytes),
                                live,
                                records,
                            };
                            if job.depth == 0 {
                                let e = job.next.entries[job.entry]
                                    .as_mut()
                                    .ok_or(StoreError::Corrupt)?;
                                e.sector = link.sector;
                                e.digest = link.digest;
                                job.entry += 1;
                                job.phase = Phase::Entry;
                            } else {
                                job.depth -= 1;
                                let parent = &mut job.frames[job.depth];
                                parent.node.items[parent.item] = link;
                                parent.item += 1;
                                job.phase = Phase::NodeVisit;
                            }
                        }
                    }
                    Phase::DataBarrier => {
                        self.device.flush().map_err(|_| StoreError::Io)?;
                        job.phase = Phase::Directory;
                    }
                    Phase::Directory => {
                        let offset = job.offset as usize * SECTOR_SIZE;
                        block.copy_from_slice(&job.header[offset..offset + SECTOR_SIZE]);
                        self.device
                            .write_sector(
                                (job.next.generation & 1) * HEAD_SECTORS + job.offset,
                                &block,
                            )
                            .map_err(|_| StoreError::Io)?;
                        job.offset += 1;
                        if job.offset == HEAD_SECTORS {
                            job.phase = Phase::RootBarrier;
                        }
                    }
                    Phase::RootBarrier => {
                        self.device.flush().map_err(|_| StoreError::Io)?;
                        return Ok(ReclaimProgress::Complete);
                    }
                }
                left -= 1;
            }
            Ok(ReclaimProgress::Pending)
        })();
        match result {
            Ok(ReclaimProgress::Complete) => {
                self.directory = owned.next;
                Ok(ReclaimProgress::Complete)
            }
            Ok(ReclaimProgress::Pending) => {
                self.reclaim = Some(owned);
                Ok(ReclaimProgress::Pending)
            }
            Err(e) => {
                self.poisoned = true;
                Err(e)
            }
        }
    }
}

#[cfg(test)]
mod memory_budget {
    extern crate std;
    use super::*;
    // Same 40-byte device descriptor as the Runtime first_boot fixture on
    // 64-bit hosts. No device is constructed or accessed by this layout test.
    struct Device([usize; 5]);
    impl BlockDevice for Device {
        fn sector_count(&self) -> u64 {
            self.0[0] as u64
        }
        fn read_sector(
            &mut self,
            _: u64,
            _: &mut [u8; SECTOR_SIZE],
        ) -> Result<(), gen_hal::services::DeviceError> {
            unreachable!()
        }
        fn write_sector(
            &mut self,
            _: u64,
            _: &[u8; SECTOR_SIZE],
        ) -> Result<(), gen_hal::services::DeviceError> {
            unreachable!()
        }
        fn flush(&mut self) -> Result<(), gen_hal::services::DeviceError> {
            unreachable!()
        }
    }
    #[test]
    fn retained_directory_and_cooperative_reclaim_scratch_are_bounded() {
        let directory = OBJECT_CAPACITY * core::mem::size_of::<Option<Entry>>()
            + RESERVATION_CAPACITY * core::mem::size_of::<Option<Reservation>>();
        let frames = MAX_DEPTH
            * (core::mem::size_of::<Frame>() + NODE_BYTES + FANOUT * core::mem::size_of::<Link>());
        let total = 2 * directory + HEAD_BYTES + frames + core::mem::size_of::<Job>();
        std::println!("OGST retained directory={directory} bytes; mounted+GC={total} bytes");
        std::println!(
            "OGST Transaction={} bytes; ObjectStore<Device40>={} bytes; boxed snapshot descriptor={} bytes; GC job={} bytes",
            core::mem::size_of::<Transaction<'_, Device>>(),
            core::mem::size_of::<ObjectStore<Device>>(),
            core::mem::size_of::<Directory>(),
            core::mem::size_of::<Job>()
        );
        assert!(directory <= 64 * 1024);
        assert!(total <= 320 * 1024);
        assert!(core::mem::size_of::<Transaction<'_, Device>>() < 128);
        assert!(core::mem::size_of::<ObjectStore<Device>>() < 256);
    }
}
